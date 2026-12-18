package com.foldclip.app.platform

import android.content.Context
import com.foldclip.app.core.CoreFailureFormatter
import com.foldclip.app.core.CoreSessionUse
import com.foldclip.app.core.FoldclipCore
import com.foldclip.app.core.FoldclipRepository
import com.foldclip.app.data.FoldclipPreferences
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.flow.first

sealed interface CaptureSessionResult<out T> {
    data class Completed<T>(val value: T) : CaptureSessionResult<T>
    data object PermissionMissing : CaptureSessionResult<Nothing>
    data object NotInitialized : CaptureSessionResult<Nothing>
    data class EngineFailed(val message: String) : CaptureSessionResult<Nothing>
}

/**
 * Runs capture work through the shared runtime, opening the saved Sync Folder for the duration
 * when the main screen is not holding a session. Permission and initialization failures are
 * returned as values so capture activities can show guidance without throwing.
 */
suspend fun <T> withCaptureSession(
    context: Context,
    block: suspend (FoldclipRepository) -> T,
): CaptureSessionResult<T> {
    val app = context.applicationContext
    val granted = try {
        AllFilesAccess.isGranted()
    } catch (_: Throwable) {
        false
    }
    if (!granted) return CaptureSessionResult.PermissionMissing

    val savedPath = try {
        FoldclipPreferences(app).syncFolderPath.first()
    } catch (e: CancellationException) {
        throw e
    } catch (_: Throwable) {
        null
    }

    val cacheDir = try {
        AndroidStoragePaths.localCacheDir(app)
    } catch (e: CancellationException) {
        throw e
    } catch (t: Throwable) {
        return CaptureSessionResult.EngineFailed(CoreFailureFormatter.describe(t))
    }

    return try {
        when (val use = FoldclipCore.shared.withSessionOrOpen(savedPath, cacheDir, block)) {
            is CoreSessionUse.Completed -> CaptureSessionResult.Completed(use.value)
            CoreSessionUse.Uninitialized -> CaptureSessionResult.NotInitialized
            is CoreSessionUse.OpenFailed -> CaptureSessionResult.EngineFailed(use.message)
        }
    } catch (e: CancellationException) {
        throw e
    } catch (t: Throwable) {
        CaptureSessionResult.EngineFailed(CoreFailureFormatter.describe(t))
    }
}
