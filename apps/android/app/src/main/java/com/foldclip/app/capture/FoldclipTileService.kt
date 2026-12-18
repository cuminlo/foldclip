package com.foldclip.app.capture

import android.app.PendingIntent
import android.content.Intent
import android.graphics.drawable.Icon
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import android.widget.Toast
import com.foldclip.app.R

/**
 * Channel 2 Quick Settings tile. A TileService has no input focus, so tapping it starts the
 * 1px [TrampolineActivity] (API 34+ through the PendingIntent overload, API 30-33 through the
 * legacy Intent overload). All errors surface as a Toast instead of crashing the tile host.
 */
class FoldclipTileService : TileService() {
    override fun onStartListening() {
        super.onStartListening()
        renderIdleTile()
    }

    override fun onTileAdded() {
        super.onTileAdded()
        renderIdleTile()
    }

    override fun onClick() {
        super.onClick()
        try {
            if (isLocked) {
                unlockAndRun { launchTrampoline() }
            } else {
                launchTrampoline()
            }
        } catch (_: Throwable) {
            showUnavailableToast()
        }
    }

    private fun renderIdleTile() {
        try {
            val tile = qsTile ?: return
            tile.label = getString(R.string.tile_label)
            tile.state = Tile.STATE_INACTIVE
            tile.icon = Icon.createWithResource(this, R.drawable.ic_tile_capture)
            tile.updateTile()
        } catch (_: Throwable) {
            // Tile host may be tearing down; there is nothing user-visible to do here.
        }
    }

    private fun launchTrampoline() {
        try {
            val intent = trampolineIntent(this)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                val pendingIntent = PendingIntent.getActivity(
                    this,
                    0,
                    intent,
                    PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
                )
                startActivityAndCollapse(pendingIntent)
            } else {
                @Suppress("DEPRECATION")
                startActivityAndCollapse(intent)
            }
        } catch (_: Throwable) {
            showUnavailableToast()
        }
    }

    private fun showUnavailableToast() {
        try {
            Toast.makeText(applicationContext, R.string.capture_tile_launch_failed, Toast.LENGTH_SHORT).show()
        } catch (_: Throwable) {
            // Application context is available while the tile service is bound.
        }
    }
}
