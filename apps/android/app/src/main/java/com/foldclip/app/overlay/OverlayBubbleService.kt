package com.foldclip.app.overlay

import android.app.AppOpsManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.graphics.Bitmap
import android.graphics.Color
import android.graphics.PixelFormat
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.SystemClock
import android.text.Editable
import android.text.TextUtils
import android.text.TextWatcher
import android.util.TypedValue
import android.view.Gravity
import android.view.HapticFeedbackConstants
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import android.view.WindowInsets
import android.view.WindowManager
import android.view.ViewTreeObserver
import android.view.animation.DecelerateInterpolator
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.core.app.NotificationCompat
import com.foldclip.app.MainActivity
import com.foldclip.app.R
import com.foldclip.app.capture.captureOutcomeMessage
import uniffi.foldclip_ffi.ClipKind
import com.foldclip.app.core.CoreResult
import com.foldclip.app.core.FoldclipRepository
import com.foldclip.app.platform.AndroidClipboardReader
import com.foldclip.app.platform.CaptureSessionResult
import com.foldclip.app.platform.ClipboardCapturePipeline
import com.foldclip.app.platform.ClipboardContent
import com.foldclip.app.platform.ClipboardWriter
import com.foldclip.app.platform.OverlayPermission
import com.foldclip.app.platform.ShareFiles
import com.foldclip.app.platform.ThumbnailCache
import com.foldclip.app.platform.withCaptureSession
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.foldclip_ffi.ClipSummary
import uniffi.foldclip_ffi.SnippetSummary

/**
 * Channel 4: foreground overlay service hosting the draggable bubble and its mini panel.
 * Captures and paste-backs go through the same core session, pipeline and clipboard writer as
 * every other channel; this class owns only window lifecycle and gesture handling.
 */
class OverlayBubbleService : Service() {
    private lateinit var windowManager: WindowManager
    private val mainHandler = Handler(Looper.getMainLooper())
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val shareFiles by lazy { ShareFiles(applicationContext) }

    private var bubbleView: OverlayBubbleView? = null
    private var bubbleParams: WindowManager.LayoutParams? = null
    private var bubbleSizePx = 0
    private var horizontalMarginPx = 0
    private var verticalMarginPx = 0

    private var panelView: OverlayPanelRoot? = null
    private var searchField: EditText? = null
    private var loadingView: View? = null
    private var errorView: TextView? = null
    private var emptyView: TextView? = null
    private var rowsContainer: LinearLayout? = null
    private var panelState = OverlayPanelState()
    private var panelJob: Job? = null
    private var panelRenderGeneration = 0
    private val panelImages = mutableMapOf<String, Bitmap>()

    private var disabled = false
    @Volatile private var destroyed = false
    private var appOpsManager: AppOpsManager? = null
    private var permissionListener: AppOpsManager.OnOpChangedListener? = null

    private var snapAnimator: android.animation.ValueAnimator? = null
    private var singleTapRunnable: Runnable? = null
    private var longPressRunnable: Runnable? = null
    private var idleRunnable: Runnable? = null
    private var clipboardFocusPending = false
    private var clipboardFocusOriginalFlags = 0
    private var clipboardFocusTimeout: Runnable? = null
    private var clipboardFocusListener: ViewTreeObserver.OnWindowFocusChangeListener? = null
    private var dragging = false
    private var longPressFired = false
    private var secondTapCandidate = false
    private var downRawX = 0f
    private var downRawY = 0f
    private var startX = 0
    private var startY = 0
    private var lastTapUpTime = 0L

    override fun onCreate() {
        super.onCreate()
        windowManager = getSystemService(WindowManager::class.java)
        createNotificationChannel()
        try {
            startForeground(NOTIFICATION_ID, buildNotification())
        } catch (_: Throwable) {
            disableBubble(OverlayDisabledReason.ServiceStartFailed)
            return
        }
        if (!OverlayPermission.isGranted(this)) {
            disableBubble(OverlayDisabledReason.PermissionRevoked)
            return
        }
        addBubble()
        startPermissionWatch()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (disabled) return START_NOT_STICKY
        if (!ensureOverlayPermission(OverlayDisabledReason.PermissionRevoked)) return START_NOT_STICKY
        if (bubbleView == null) addBubble()
        return START_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        if (disabled) return
        if (panelView != null) collapsePanel()
        repositionBubble()
    }

    override fun onTrimMemory(level: Int) {
        panelImages.clear()
        super.onTrimMemory(level)
    }

    override fun onDestroy() {
        destroyed = true
        stopPermissionWatch()
        restoreClipboardFocus()
        cancelPendingGestures()
        snapAnimator?.cancel()
        snapAnimator = null
        bubbleView?.animate()?.cancel()
        val wasDisabled = disabled
        teardownViews()
        if (!wasDisabled && OverlayBubbleStatus.state.value is OverlayBubbleState.Running) {
            OverlayBubbleStatus.markStopped()
        }
        scope.cancel()
        stopForeground(STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    // ---- Permission lifecycle ---------------------------------------------------------------

    private fun startPermissionWatch() {
        val appOps = getSystemService(AppOpsManager::class.java) ?: return
        val listener = AppOpsManager.OnOpChangedListener { op, packageName ->
            if (op == AppOpsManager.OPSTR_SYSTEM_ALERT_WINDOW && packageName == this.packageName) {
                mainHandler.post {
                    if (!destroyed && !disabled && !OverlayPermission.isGranted(this)) {
                        disableBubble(OverlayDisabledReason.PermissionRevoked)
                    }
                }
            }
        }
        try {
            appOps.startWatchingMode(
                AppOpsManager.OPSTR_SYSTEM_ALERT_WINDOW,
                packageName,
                listener,
            )
            appOpsManager = appOps
            permissionListener = listener
        } catch (_: Throwable) {
            // Fall back to per-touch and window-exception checks.
        }
    }

    private fun stopPermissionWatch() {
        val ops = appOpsManager
        val listener = permissionListener
        if (ops != null && listener != null) {
            runCatching { ops.stopWatchingMode(listener) }
        }
        appOpsManager = null
        permissionListener = null
    }

    private fun ensureOverlayPermission(reason: OverlayDisabledReason): Boolean {
        if (disabled) return false
        if (OverlayPermission.isGranted(this)) return true
        disableBubble(reason)
        return false
    }

    private fun disableBubble(reason: OverlayDisabledReason) {
        if (disabled) return
        disabled = true
        restoreClipboardFocus()
        OverlayBubbleStatus.markDisabled(reason)
        OverlayServiceController.persistDisabled(this)
        cancelPendingGestures()
        snapAnimator?.cancel()
        snapAnimator = null
        bubbleView?.animate()?.cancel()
        teardownViews()
        stopSelf()
    }

    // ---- Bubble window ----------------------------------------------------------------------

    private fun addBubble() {
        if (disabled || bubbleView != null) return
        if (!ensureOverlayPermission(OverlayDisabledReason.PermissionRevoked)) return
        val (width, height) = screenSize()
        val size = dp(BUBBLE_SIZE_DP)
        val margin = dp(BUBBLE_MARGIN_DP)
        val verticalMargin = maxOf(margin, topInsetPx())
        val params = WindowManager.LayoutParams(
            size,
            size,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.TOP or Gravity.START
            x = OverlayBubbleBehavior.restingX(BubbleEdge.Right, size, width, margin)
            y = OverlayBubbleBehavior.clamp(
                0,
                (height * INITIAL_Y_FRACTION).roundToInt(),
                size,
                width,
                height,
                verticalMargin,
            ).y
            title = "Foldclip overlay bubble"
        }
        val view = OverlayBubbleView(this).apply {
            alpha = OverlayBubbleBehavior.ACTIVE_ALPHA
        }
        view.setOnTouchListener { v, event -> handleBubbleTouch(v, event) }

        bubbleSizePx = size
        horizontalMarginPx = margin
        verticalMarginPx = verticalMargin
        bubbleParams = params
        bubbleView = view
        try {
            windowManager.addView(view, params)
        } catch (_: Throwable) {
            bubbleView = null
            bubbleParams = null
            disableBubble(OverlayDisabledReason.WindowError)
            return
        }
        isRunning = true
        OverlayBubbleStatus.markRunning()
        scheduleIdle()
    }

    private fun repositionBubble() {
        val view = bubbleView ?: return
        val params = bubbleParams ?: return
        if (disabled) return
        val (width, height) = screenSize()
        val margin = dp(BUBBLE_MARGIN_DP)
        verticalMarginPx = maxOf(margin, topInsetPx())
        val edge = OverlayBubbleBehavior.edgeFor(params.x + bubbleSizePx / 2f, width)
        val targetX = OverlayBubbleBehavior.restingX(edge, bubbleSizePx, width, margin)
        val pos = OverlayBubbleBehavior.clamp(
            targetX,
            params.y,
            bubbleSizePx,
            width,
            height,
            verticalMarginPx,
        )
        params.x = pos.x
        params.y = pos.y
        try {
            windowManager.updateViewLayout(view, params)
        } catch (_: Throwable) {
            disableBubble(OverlayDisabledReason.WindowError)
        }
    }

    private fun handleBubbleTouch(view: View, event: MotionEvent): Boolean {
        if (disabled) return true
        if (!ensureOverlayPermission(OverlayDisabledReason.PermissionRevoked)) return true
        if (clipboardFocusPending) {
            restoreClipboardFocus()
            if (disabled) return true
        }
        if (panelView != null) {
            cancelLongPress()
            cancelSingleTap()
            dragging = false
            longPressFired = false
            secondTapCandidate = false
            return true
        }
        val params = bubbleParams ?: return true
        val slop = ViewConfiguration.get(this).scaledTouchSlop
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                markActive()
                dragging = false
                longPressFired = false
                downRawX = event.rawX
                downRawY = event.rawY
                startX = params.x
                startY = params.y
                val now = SystemClock.uptimeMillis()
                val doubleTimeout = ViewConfiguration.getDoubleTapTimeout().toLong()
                secondTapCandidate = lastTapUpTime > 0L && now - lastTapUpTime <= doubleTimeout
                if (secondTapCandidate) cancelSingleTap()
                scheduleLongPress()
                return true
            }

            MotionEvent.ACTION_MOVE -> {
                val dx = event.rawX - downRawX
                val dy = event.rawY - downRawY
                if (!dragging && hypot(dx.toDouble(), dy.toDouble()) > slop) {
                    dragging = true
                    cancelLongPress()
                    cancelSingleTap()
                }
                if (dragging) {
                    val (width, height) = screenSize()
                    val pos = OverlayBubbleBehavior.clamp(
                        (startX + dx).roundToInt(),
                        (startY + dy).roundToInt(),
                        bubbleSizePx,
                        width,
                        height,
                        verticalMarginPx,
                    )
                    params.x = pos.x
                    params.y = pos.y
                    updateBubbleLayout()
                }
                return true
            }

            MotionEvent.ACTION_UP -> {
                cancelLongPress()
                if (dragging) {
                    dragging = false
                    secondTapCandidate = false
                    lastTapUpTime = 0L
                    val (width, _) = screenSize()
                    val edge = OverlayBubbleBehavior.edgeFor(params.x + bubbleSizePx / 2f, width)
                    snapTo(edge)
                    scheduleIdle()
                } else if (longPressFired) {
                    longPressFired = false
                    secondTapCandidate = false
                    lastTapUpTime = 0L
                } else if (secondTapCandidate) {
                    secondTapCandidate = false
                    lastTapUpTime = 0L
                    cancelSingleTap()
                    view.performClick()
                    expandPanel()
                } else {
                    lastTapUpTime = SystemClock.uptimeMillis()
                    scheduleSingleTap()
                }
                return true
            }

            MotionEvent.ACTION_CANCEL -> {
                cancelLongPress()
                cancelSingleTap()
                longPressFired = false
                secondTapCandidate = false
                if (dragging) {
                    dragging = false
                    val (width, _) = screenSize()
                    val edge = OverlayBubbleBehavior.edgeFor(params.x + bubbleSizePx / 2f, width)
                    snapTo(edge)
                }
                scheduleIdle()
                return true
            }
        }
        return true
    }

    private fun updateBubbleLayout() {
        val view = bubbleView ?: return
        val params = bubbleParams ?: return
        if (disabled) return
        try {
            windowManager.updateViewLayout(view, params)
        } catch (_: Throwable) {
            disableBubble(OverlayDisabledReason.WindowError)
        }
    }

    private fun snapTo(edge: BubbleEdge) {
        val view = bubbleView ?: return
        val params = bubbleParams ?: return
        val (width, _) = screenSize()
        val targetX = OverlayBubbleBehavior.restingX(edge, bubbleSizePx, width, horizontalMarginPx)
        snapAnimator?.cancel()
        if (params.x == targetX) {
            updateBubbleLayout()
            return
        }
        val animator = android.animation.ValueAnimator.ofInt(params.x, targetX).apply {
            duration = SNAP_DURATION_MS
            interpolator = DecelerateInterpolator()
            addUpdateListener { animation ->
                if (disabled || bubbleView !== view) return@addUpdateListener
                val animated = animation.animatedValue as Int
                params.x = animated
                try {
                    windowManager.updateViewLayout(view, params)
                } catch (_: Throwable) {
                    disableBubble(OverlayDisabledReason.WindowError)
                }
            }
        }
        snapAnimator = animator
        animator.start()
    }

    private fun markActive() {
        cancelIdle()
        snapAnimator?.cancel()
        bubbleView?.animate()?.cancel()
        bubbleView?.alpha = OverlayBubbleBehavior.ACTIVE_ALPHA
    }

    private fun scheduleIdle() {
        cancelIdle()
        if (disabled || panelView != null) return
        val runnable = Runnable {
            idleRunnable = null
            if (disabled || panelView != null) return@Runnable
            val target = OverlayBubbleBehavior.targetAlpha(idle = true)
            bubbleView?.animate()?.alpha(target)?.setDuration(IDLE_FADE_MS)?.start()
        }
        idleRunnable = runnable
        mainHandler.postDelayed(runnable, OverlayBubbleBehavior.IDLE_DELAY_MS)
    }

    private fun cancelIdle() {
        idleRunnable?.let { mainHandler.removeCallbacks(it) }
        idleRunnable = null
    }

    private fun scheduleSingleTap() {
        cancelSingleTap()
        val runnable = Runnable {
            singleTapRunnable = null
            lastTapUpTime = 0L
            onBubbleSingleTap()
        }
        singleTapRunnable = runnable
        mainHandler.postDelayed(runnable, ViewConfiguration.getDoubleTapTimeout().toLong())
    }

    private fun cancelSingleTap() {
        singleTapRunnable?.let { mainHandler.removeCallbacks(it) }
        singleTapRunnable = null
    }

    private fun scheduleLongPress() {
        cancelLongPress()
        val runnable = Runnable {
            longPressRunnable = null
            if (disabled || dragging || panelView != null) return@Runnable
            longPressFired = true
            secondTapCandidate = false
            cancelSingleTap()
            bubbleView?.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
            expandPanel()
        }
        longPressRunnable = runnable
        mainHandler.postDelayed(runnable, ViewConfiguration.getLongPressTimeout().toLong())
    }

    private fun cancelLongPress() {
        longPressRunnable?.let { mainHandler.removeCallbacks(it) }
        longPressRunnable = null
    }

    private fun cancelPendingGestures() {
        cancelSingleTap()
        cancelLongPress()
        cancelIdle()
        dragging = false
        longPressFired = false
        secondTapCandidate = false
        lastTapUpTime = 0L
    }

    // ---- Single tap capture ----------------------------------------------------------------

    private fun onBubbleSingleTap() {
        if (disabled) return
        if (!ensureOverlayPermission(OverlayDisabledReason.PermissionRevoked)) return
        scheduleIdle()
        if (panelView != null) return
        val view = bubbleView ?: return
        val params = bubbleParams ?: return
        if (view.hasWindowFocus()) {
            processClipboardContent(AndroidClipboardReader.read(this))
            return
        }
        if (clipboardFocusPending) return
        clipboardFocusOriginalFlags = params.flags
        // Temporarily drop FLAG_NOT_FOCUSABLE so this UID owns input focus long enough to read
        // Android 10+ clipboard, then restore focus to the foreground app immediately.
        params.flags = params.flags and WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE.inv()
        view.isFocusable = true
        view.isFocusableInTouchMode = true
        try {
            windowManager.updateViewLayout(view, params)
        } catch (_: Throwable) {
            params.flags = clipboardFocusOriginalFlags
            disableBubble(OverlayDisabledReason.WindowError)
            return
        }
        clipboardFocusPending = true
        val listener = ViewTreeObserver.OnWindowFocusChangeListener { hasFocus ->
            if (hasFocus && clipboardFocusPending) completeClipboardReadWithFocus()
        }
        clipboardFocusListener = listener
        view.viewTreeObserver.addOnWindowFocusChangeListener(listener)
        val timeout = Runnable {
            if (clipboardFocusPending) completeClipboardReadWithFocus()
        }
        clipboardFocusTimeout = timeout
        mainHandler.postDelayed(timeout, CLIPBOARD_FOCUS_TIMEOUT_MS)
        view.requestFocus()
        if (view.hasWindowFocus() && clipboardFocusPending) completeClipboardReadWithFocus()
    }

    private fun completeClipboardReadWithFocus() {
        if (!clipboardFocusPending || disabled || destroyed) return
        val content = AndroidClipboardReader.read(this)
        restoreClipboardFocus()
        if (!disabled && !destroyed) processClipboardContent(content)
    }

    private fun restoreClipboardFocus() {
        if (!clipboardFocusPending) return
        clipboardFocusPending = false
        clipboardFocusTimeout?.let { mainHandler.removeCallbacks(it) }
        clipboardFocusTimeout = null
        removeClipboardFocusListener()
        val view = bubbleView
        val params = bubbleParams
        if (params != null) params.flags = clipboardFocusOriginalFlags
        view?.isFocusable = false
        view?.isFocusableInTouchMode = false
        if (view != null && params != null && !disabled && !destroyed) {
            try {
                windowManager.updateViewLayout(view, params)
            } catch (_: Throwable) {
                disableBubble(OverlayDisabledReason.WindowError)
            }
        }
    }

    private fun removeClipboardFocusListener() {
        val listener = clipboardFocusListener ?: return
        clipboardFocusListener = null
        val observer = bubbleView?.viewTreeObserver ?: return
        runCatching { observer.removeOnWindowFocusChangeListener(listener) }
    }

    private fun processClipboardContent(content: ClipboardContent) {
        if (disabled) return
        if (content !is ClipboardContent.Text && content !is ClipboardContent.Image) {
            val messageRes = when (content) {
                ClipboardContent.Empty -> R.string.capture_empty
                ClipboardContent.Sensitive -> R.string.capture_sensitive_ignored
                ClipboardContent.Unsupported -> R.string.capture_unsupported
                is ClipboardContent.Failed -> R.string.capture_read_failed
                else -> null
            }
            if (messageRes != null) Toast.makeText(this, messageRes, Toast.LENGTH_SHORT).show()
            return
        }
        scope.launch {
            try {
                when (
                    val session = withCaptureSession(this@OverlayBubbleService) { repository ->
                        ClipboardCapturePipeline.captureClipboardContent(
                            this@OverlayBubbleService,
                            content,
                            repository,
                        )
                    }
                ) {
                    is CaptureSessionResult.Completed -> Toast.makeText(
                        this@OverlayBubbleService,
                        captureOutcomeMessage(this@OverlayBubbleService, session.value),
                        Toast.LENGTH_SHORT,
                    ).show()

                    CaptureSessionResult.PermissionMissing -> Toast.makeText(
                        this@OverlayBubbleService,
                        R.string.capture_permission_missing,
                        Toast.LENGTH_SHORT,
                    ).show()

                    CaptureSessionResult.NotInitialized -> Toast.makeText(
                        this@OverlayBubbleService,
                        R.string.capture_not_initialized,
                        Toast.LENGTH_SHORT,
                    ).show()

                    is CaptureSessionResult.EngineFailed -> Toast.makeText(
                        this@OverlayBubbleService,
                        getString(R.string.capture_engine_failed, session.message),
                        Toast.LENGTH_SHORT,
                    ).show()
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Throwable) {
                Toast.makeText(
                    this@OverlayBubbleService,
                    R.string.capture_engine_failed_generic,
                    Toast.LENGTH_SHORT,
                ).show()
            }
        }
    }

    // ---- Mini floating panel ----------------------------------------------------------------

    private fun expandPanel() {
        if (disabled) return
        if (!ensureOverlayPermission(OverlayDisabledReason.PermissionRevoked)) return
        if (panelView != null) return
        restoreClipboardFocus()
        if (disabled) return
        cancelPendingGestures()
        snapAnimator?.cancel()
        bubbleView?.animate()?.cancel()
        bubbleView?.visibility = View.GONE
        panelState = OverlayPanelState().opened()
        panelRenderGeneration++
        panelImages.clear()
        val root = buildPanelView()
        val params = WindowManager.LayoutParams(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY,
            WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN or
                WindowManager.LayoutParams.FLAG_DIM_BEHIND,
            PixelFormat.TRANSLUCENT,
        ).apply {
            gravity = Gravity.CENTER
            dimAmount = 0.25f
            softInputMode = WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE
        }
        try {
            windowManager.addView(root, params)
        } catch (_: Throwable) {
            clearPanelReferences()
            panelState = panelState.closed()
            bubbleView?.visibility = View.VISIBLE
            disableBubble(OverlayDisabledReason.WindowError)
            return
        }
        panelView = root
        renderPanel()
        loadPanel()
    }

    private fun collapsePanel() {
        if (panelView == null) return
        panelJob?.cancel()
        panelJob = null
        panelView?.let { view -> runCatching { windowManager.removeView(view) } }
        clearPanelReferences()
        panelRenderGeneration++
        panelImages.clear()
        panelState = panelState.closed()
        bubbleView?.let { view ->
            view.animate()?.cancel()
            view.visibility = View.VISIBLE
            view.alpha = OverlayBubbleBehavior.ACTIVE_ALPHA
        }
        scheduleIdle()
    }

    private fun buildPanelView(): OverlayPanelRoot {
        val (screenWidth, screenHeight) = screenSize()
        val root = OverlayPanelRoot(this).apply {
            setBackgroundColor(Color.TRANSPARENT)
            isClickable = true
            onBackPressed = { collapsePanel() }
            setOnClickListener { collapsePanel() }
        }
        val cardWidth = minOf(screenWidth - dp(32), dp(360)).coerceAtLeast(dp(240))
        val cardHeight = minOf(screenHeight - dp(120), dp(520)).coerceAtLeast(dp(280))
        val card = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(14), dp(16), dp(12))
            background = GradientDrawable().apply {
                cornerRadius = dp(20).toFloat()
                setColor(getColor(R.color.window_background))
                setStroke(dp(1), 0x22000000)
            }
            elevation = dp(12).toFloat()
            isClickable = true
            setOnClickListener { }
        }
        root.addView(
            card,
            FrameLayout.LayoutParams(cardWidth, cardHeight, Gravity.CENTER).apply {
                leftMargin = dp(16)
                rightMargin = dp(16)
                topMargin = dp(24)
                bottomMargin = dp(24)
            },
        )

        val header = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val title = TextView(this).apply {
            text = getString(R.string.overlay_panel_title)
            textSize = 17f
            setTextColor(0xFF1F1B16.toInt())
            setTypeface(typeface, Typeface.BOLD)
        }
        header.addView(title, LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f))
        val close = TextView(this).apply {
            text = getString(R.string.overlay_panel_close)
            textSize = 13f
            setTextColor(getColor(R.color.ic_launcher_background))
            setPadding(dp(8), dp(4), dp(4), dp(4))
            setOnClickListener { collapsePanel() }
        }
        header.addView(close)
        card.addView(header, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))

        val field = EditText(this).apply {
            setHint(R.string.overlay_panel_search_hint)
            isSingleLine = true
            imeOptions = EditorInfo.IME_ACTION_SEARCH
            textSize = 15f
            setTextColor(0xFF1F1B16.toInt())
            setHintTextColor(0x991F1B16.toInt())
            setPadding(dp(12), dp(10), dp(12), dp(10))
            background = GradientDrawable().apply {
                cornerRadius = dp(12).toFloat()
                setColor(0xFFFFFFFF.toInt())
                setStroke(dp(1), 0x331F1B16)
            }
            addTextChangedListener(object : TextWatcher {
                override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
                override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
                override fun afterTextChanged(s: Editable?) {
                    onSearchChanged(s?.toString().orEmpty())
                }
            })
        }
        searchField = field
        card.addView(
            field,
            LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply {
                topMargin = dp(10)
                bottomMargin = dp(8)
            },
        )

        val loading = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            visibility = View.GONE
        }
        loading.addView(ProgressBar(this))
        loading.addView(
            TextView(this).apply {
                text = getString(R.string.overlay_panel_loading)
                textSize = 13f
                setTextColor(0x991F1B16.toInt())
                setPadding(dp(8), 0, 0, 0)
            },
        )
        loadingView = loading
        card.addView(loading, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))

        val error = TextView(this).apply {
            textSize = 13f
            setTextColor(0xFFB3261E.toInt())
            visibility = View.GONE
            setPadding(0, dp(6), 0, dp(6))
        }
        errorView = error
        card.addView(error, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))

        val scroll = ScrollView(this).apply {
            isFillViewport = true
            overScrollMode = View.OVER_SCROLL_IF_CONTENT_SCROLLS
        }
        val rows = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        rowsContainer = rows
        scroll.addView(rows, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.WRAP_CONTENT))
        card.addView(scroll, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f))

        val empty = TextView(this).apply {
            text = getString(R.string.overlay_panel_empty)
            textSize = 13f
            setTextColor(0x991F1B16.toInt())
            gravity = Gravity.CENTER
            visibility = View.GONE
            setPadding(0, dp(20), 0, dp(20))
        }
        emptyView = empty
        card.addView(empty, LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT))
        return root
    }

    private fun onSearchChanged(text: String) {
        if (panelView == null) return
        val next = panelState.withQuery(text)
        if (next == panelState) return
        panelState = next
        renderPanel()
        loadPanel()
    }

    private fun renderPanel() {
        val rows = rowsContainer ?: return
        panelRenderGeneration++
        loadingView?.visibility = if (panelState.loading) View.VISIBLE else View.GONE
        errorView?.let { view ->
            val error = panelState.error
            view.text = error.orEmpty()
            view.visibility = if (error != null) View.VISIBLE else View.GONE
        }
        emptyView?.visibility =
            if (!panelState.loading && panelState.error == null && panelState.content.isEmpty) View.VISIBLE else View.GONE
        rows.removeAllViews()
        panelState.content.groups.forEach { group ->
            rows.addView(sectionHeader(group.section), LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT,
            ).apply {
                topMargin = dp(8)
                bottomMargin = dp(2)
            })
            group.rows.forEach { row ->
                rows.addView(buildRow(row), LinearLayout.LayoutParams(
                    LinearLayout.LayoutParams.MATCH_PARENT,
                    LinearLayout.LayoutParams.WRAP_CONTENT,
                ))
            }
        }
    }

    private fun sectionHeader(section: OverlayPanelSection): TextView = TextView(this).apply {
        text = getString(sectionLabelRes(section))
        textSize = 12f
        setTextColor(getColor(R.color.ic_launcher_background))
        setTypeface(typeface, Typeface.BOLD)
        setPadding(dp(4), dp(2), dp(4), dp(2))
    }

    private fun sectionLabelRes(section: OverlayPanelSection): Int = when (section) {
        OverlayPanelSection.Pinned -> R.string.overlay_panel_section_pinned
        OverlayPanelSection.Recent -> R.string.overlay_panel_section_recent
        OverlayPanelSection.Snippets -> R.string.overlay_panel_section_snippets
        OverlayPanelSection.SearchClips -> R.string.overlay_panel_section_search_clips
        OverlayPanelSection.SearchSnippets -> R.string.overlay_panel_section_search_snippets
    }

    private fun buildRow(row: OverlayPanelRow): View {
        val rowView = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = dp(48)
            setPadding(dp(8), dp(8), dp(8), dp(8))
            isClickable = true
            isFocusable = true
            val attr = TypedValue()
            if (theme.resolveAttribute(android.R.attr.selectableItemBackground, attr, true)) {
                setBackgroundResource(attr.resourceId)
            }
            setOnClickListener { onPanelRowTapped(row) }
        }
        when (row) {
            is OverlayPanelRow.Clip -> {
                val clip = row.clip
                if (clip.kind == ClipKind.IMAGE && !clip.thumbnailPath.isNullOrBlank()) {
                    val thumbPath = clip.thumbnailPath
                    if (thumbPath != null) {
                        val imageView = ImageView(this).apply {
                            scaleType = ImageView.ScaleType.CENTER_CROP
                            tag = thumbPath
                            background = GradientDrawable().apply {
                                cornerRadius = dp(8).toFloat()
                                setColor(0xFFE6DFD6.toInt())
                            }
                            clipToOutline = true
                        }
                        rowView.addView(
                            imageView,
                            LinearLayout.LayoutParams(dp(44), dp(44)).apply { rightMargin = dp(12) },
                        )
                        bindThumbnail(imageView, thumbPath)
                    }
                }
                val preview = clip.previewText.trim().ifEmpty {
                    getString(if (clip.kind == ClipKind.IMAGE) R.string.history_image_clip else R.string.history_text_clip)
                }
                rowView.addView(
                    rowText(preview, bold = false),
                    LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
                )
            }

            is OverlayPanelRow.Snippet -> {
                val title = row.snippet.title.trim().ifEmpty {
                    getString(R.string.overlay_panel_snippet_fallback)
                }
                rowView.addView(
                    rowText(title, bold = true),
                    LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f),
                )
            }
        }
        return rowView
    }

    private fun rowText(text: String, bold: Boolean): TextView = TextView(this).apply {
        this.text = text
        textSize = 14f
        maxLines = 2
        ellipsize = TextUtils.TruncateAt.END
        setTextColor(0xFF1F1B16.toInt())
        if (bold) setTypeface(typeface, Typeface.BOLD)
    }

    private fun bindThumbnail(imageView: ImageView, path: String) {
        panelImages[path]?.let { bitmap ->
            imageView.setImageBitmap(bitmap)
            return
        }
        val generation = panelRenderGeneration
        val targetPx = dp(48)
        scope.launch {
            val bitmap = withContext(Dispatchers.IO) {
                try {
                    ThumbnailCache.decodeDiskThumbnail(path, targetPx)
                } catch (_: Throwable) {
                    null
                }
            } ?: return@launch
            if (disabled || panelView == null || generation != panelRenderGeneration || imageView.tag != path) {
                return@launch
            }
            if (panelImages.size < PANEL_IMAGE_CACHE_LIMIT) panelImages[path] = bitmap
            imageView.setImageBitmap(bitmap)
        }
    }

    private fun loadPanel() {
        panelJob?.cancel()
        val current = panelState
        if (!current.isOpen) return
        if (!current.loading) {
            renderPanel()
            return
        }
        val query = current.query
        panelJob = scope.launch {
            if (query.isNotBlank()) delay(SEARCH_DEBOUNCE_MS)
            val outcome: PanelFetchOutcome = try {
                when (
                    val session = withCaptureSession(this@OverlayBubbleService) { repository ->
                        fetchPanelContent(repository, query)
                    }
                ) {
                    is CaptureSessionResult.Completed -> session.value
                    CaptureSessionResult.PermissionMissing -> PanelFetchOutcome.Failure(
                        getString(R.string.overlay_panel_files_permission_missing),
                    )
                    CaptureSessionResult.NotInitialized -> PanelFetchOutcome.Failure(
                        getString(R.string.overlay_panel_not_initialized),
                    )
                    is CaptureSessionResult.EngineFailed -> PanelFetchOutcome.Failure(
                        getString(R.string.capture_engine_failed, session.message),
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (t: Throwable) {
                PanelFetchOutcome.Failure(
                    t.message ?: getString(R.string.capture_engine_failed_generic),
                )
            }
            if (disabled || panelView == null) return@launch
            val updated = when (outcome) {
                is PanelFetchOutcome.Success -> panelState.withContent(query, outcome.content)
                is PanelFetchOutcome.Failure -> panelState.withError(query, outcome.message)
            }
            if (updated == panelState) return@launch
            panelState = updated
            renderPanel()
        }
    }

    private suspend fun fetchPanelContent(
        repository: FoldclipRepository,
        query: String,
    ): PanelFetchOutcome {
        if (query.isBlank()) {
            val overview = when (val overviewResult = repository.historyOverview()) {
                is CoreResult.Ok -> overviewResult.value
                is CoreResult.Failed -> return PanelFetchOutcome.Failure(
                    getString(R.string.overlay_panel_load_failed, overviewResult.message),
                )
                CoreResult.Unavailable -> return PanelFetchOutcome.Failure(
                    getString(R.string.overlay_folder_unavailable),
                )
            }
            val snippets = when (val snippetsResult = repository.listEnabledSnippetSummaries()) {
                is CoreResult.Ok -> snippetsResult.value
                else -> emptyList()
            }
            return PanelFetchOutcome.Success(OverlayPanelModel.browse(overview, snippets))
        }
        val results = when (val searchResult = repository.search(query, limit = OverlayPanelModel.SEARCH_LIMIT)) {
            is CoreResult.Ok -> searchResult.value
            is CoreResult.Failed -> return PanelFetchOutcome.Failure(
                getString(R.string.overlay_panel_load_failed, searchResult.message),
            )
            CoreResult.Unavailable -> return PanelFetchOutcome.Failure(
                getString(R.string.overlay_folder_unavailable),
            )
        }
        return PanelFetchOutcome.Success(OverlayPanelModel.search(results))
    }

    private fun onPanelRowTapped(row: OverlayPanelRow) {
        if (disabled) return
        if (!ensureOverlayPermission(OverlayDisabledReason.PermissionRevoked)) return
        scope.launch {
            val outcome = try {
                when (
                    val session = withCaptureSession(this@OverlayBubbleService) { repository ->
                        copyPanelRow(repository, row)
                    }
                ) {
                    is CaptureSessionResult.Completed -> session.value
                    CaptureSessionResult.PermissionMissing -> PanelCopyOutcome.Failure(
                        getString(R.string.capture_permission_missing),
                    )
                    CaptureSessionResult.NotInitialized -> PanelCopyOutcome.Failure(
                        getString(R.string.overlay_panel_not_initialized),
                    )
                    is CaptureSessionResult.EngineFailed -> PanelCopyOutcome.Failure(
                        getString(R.string.capture_engine_failed, session.message),
                    )
                }
            } catch (e: CancellationException) {
                throw e
            } catch (_: Throwable) {
                PanelCopyOutcome.Failure(getString(R.string.capture_engine_failed_generic))
            }
            when (outcome) {
                is PanelCopyOutcome.Success -> {
                    collapsePanel()
                    Toast.makeText(this@OverlayBubbleService, outcome.message, Toast.LENGTH_SHORT).show()
                }
                is PanelCopyOutcome.Failure -> Toast.makeText(
                    this@OverlayBubbleService,
                    outcome.message,
                    Toast.LENGTH_SHORT,
                ).show()
            }
        }
    }

    private suspend fun copyPanelRow(
        repository: FoldclipRepository,
        row: OverlayPanelRow,
    ): PanelCopyOutcome = when (row) {
        is OverlayPanelRow.Clip -> copyClip(repository, row.clip)
        is OverlayPanelRow.Snippet -> copySnippet(repository, row.snippet)
    }

    private suspend fun copyClip(repository: FoldclipRepository, clip: ClipSummary): PanelCopyOutcome {
        val moveToTop = when (val config = repository.config()) {
            is CoreResult.Ok -> config.value.config.history.moveToTopOnPaste
            else -> true
        }
        return if (clip.kind == ClipKind.IMAGE) {
            when (val copied = repository.imageForCopy(clip.relativePath, moveToTop)) {
                is CoreResult.Ok -> {
                    val bytes = copied.value.first
                    val relativePath = copied.value.second
                    val shared = runCatching { shareFiles.writeImage(relativePath, bytes) }
                    val image = shared.getOrNull()
                    if (image != null) {
                        ClipboardWriter.copyImage(this, image.uri, bytes)
                        PanelCopyOutcome.Success(getString(R.string.overlay_copy_image_done))
                    } else {
                        PanelCopyOutcome.Failure(
                            getString(
                                R.string.overlay_copy_image_failed,
                                shared.exceptionOrNull()?.message ?: getString(R.string.overlay_unknown_error),
                            ),
                        )
                    }
                }
                is CoreResult.Failed -> PanelCopyOutcome.Failure(
                    getString(R.string.overlay_copy_image_failed, copied.message),
                )
                CoreResult.Unavailable -> PanelCopyOutcome.Failure(
                    getString(R.string.overlay_folder_unavailable),
                )
            }
        } else {
            when (val copied = repository.textForCopy(clip.relativePath, moveToTop)) {
                is CoreResult.Ok -> {
                    ClipboardWriter.copyText(this, copied.value.text)
                    PanelCopyOutcome.Success(getString(R.string.overlay_copy_text_done))
                }
                is CoreResult.Failed -> PanelCopyOutcome.Failure(
                    getString(R.string.overlay_copy_failed, copied.message),
                )
                CoreResult.Unavailable -> PanelCopyOutcome.Failure(
                    getString(R.string.overlay_folder_unavailable),
                )
            }
        }
    }

    private suspend fun copySnippet(
        repository: FoldclipRepository,
        snippet: SnippetSummary,
    ): PanelCopyOutcome = when (val loaded = repository.readSnippet(snippet.relativePath)) {
        is CoreResult.Ok -> {
            ClipboardWriter.copyText(this, loaded.value.body)
            PanelCopyOutcome.Success(getString(R.string.overlay_copy_snippet_done))
        }
        is CoreResult.Failed -> PanelCopyOutcome.Failure(
            getString(R.string.overlay_copy_failed, loaded.message),
        )
        CoreResult.Unavailable -> PanelCopyOutcome.Failure(
            getString(R.string.overlay_folder_unavailable),
        )
    }

    private fun clearPanelReferences() {
        panelView = null
        searchField = null
        loadingView = null
        errorView = null
        emptyView = null
        rowsContainer = null
    }

    private fun teardownViews() {
        removeClipboardFocusListener()
        panelJob?.cancel()
        panelJob = null
        panelView?.let { view -> runCatching { windowManager.removeView(view) } }
        bubbleView?.let { view -> runCatching { windowManager.removeView(view) } }
        clearPanelReferences()
        bubbleView = null
        bubbleParams = null
        panelState = panelState.closed()
        panelImages.clear()
        panelRenderGeneration++
        isRunning = false
    }

    // ---- Window helpers and notification ----------------------------------------------------

    private fun screenSize(): Pair<Int, Int> {
        val bounds = windowManager.currentWindowMetrics.bounds
        val metrics = resources.displayMetrics
        val width = if (bounds.width() > 0) bounds.width() else metrics.widthPixels
        val height = if (bounds.height() > 0) bounds.height() else metrics.heightPixels
        return width to height
    }

    private fun topInsetPx(): Int = try {
        windowManager.currentWindowMetrics.windowInsets
            .getInsetsIgnoringVisibility(WindowInsets.Type.statusBars() or WindowInsets.Type.displayCutout())
            .top
    } catch (_: Throwable) {
        0
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).roundToInt()

    private fun createNotificationChannel() {
        val manager = getSystemService(NotificationManager::class.java) ?: return
        val channel = NotificationChannel(
            CHANNEL_ID,
            getString(R.string.overlay_notification_channel),
            NotificationManager.IMPORTANCE_LOW,
        ).apply {
            description = getString(R.string.overlay_notification_text)
            setShowBadge(false)
        }
        manager.createNotificationChannel(channel)
    }

    private fun buildNotification(): android.app.Notification {
        val contentIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_foldclip_mark)
            .setContentTitle(getString(R.string.overlay_notification_title))
            .setContentText(getString(R.string.overlay_notification_text))
            .setContentIntent(contentIntent)
            .setOngoing(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .build()
    }

    companion object {
        private const val CLIPBOARD_FOCUS_TIMEOUT_MS = 350L
        @Volatile
        var isRunning: Boolean = false
            private set

        private const val CHANNEL_ID = "foldclip_overlay_bubble"
        private const val NOTIFICATION_ID = 4106
        private const val BUBBLE_SIZE_DP = 56
        private const val BUBBLE_MARGIN_DP = 12
        private const val INITIAL_Y_FRACTION = 0.35f
        private const val SNAP_DURATION_MS = 180L
        private const val IDLE_FADE_MS = 300L
        private const val SEARCH_DEBOUNCE_MS = 180L
        private const val PANEL_IMAGE_CACHE_LIMIT = 24
    }
}

/** Full-screen transparent panel host: outside tap and Back collapse, card consumes inner touches. */
private class OverlayPanelRoot(context: Context) : FrameLayout(context) {
    var onBackPressed: (() -> Unit)? = null

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (event.keyCode == KeyEvent.KEYCODE_BACK && event.action == KeyEvent.ACTION_UP) {
            onBackPressed?.invoke()
            return true
        }
        return super.dispatchKeyEvent(event)
    }
}

private sealed interface PanelFetchOutcome {
    data class Success(val content: OverlayPanelContent) : PanelFetchOutcome
    data class Failure(val message: String) : PanelFetchOutcome
}

private sealed interface PanelCopyOutcome {
    data class Success(val message: String) : PanelCopyOutcome
    data class Failure(val message: String) : PanelCopyOutcome
}
