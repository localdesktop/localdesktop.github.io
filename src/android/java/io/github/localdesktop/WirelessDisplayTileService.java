package io.github.localdesktop;

import android.app.PendingIntent;
import android.content.Intent;
import android.os.Build;
import android.service.quicksettings.Tile;
import android.service.quicksettings.TileService;

/**
 * Android Quick Settings tile so users can toggle Wireless Display directly from the notification
 * shade without cluttering the full-screen Linux desktop.
 */
public final class WirelessDisplayTileService extends TileService {
    @Override
    public void onStartListening() {
        super.onStartListening();
        syncTile();
    }

    @Override
    public void onClick() {
        super.onClick();
        if (WirelessDisplay.isRunning()) {
            WirelessDisplay.stopFromUi(this);
            syncTile();
            return;
        }

        if (WirelessDisplay.hasActiveActivity()) {
            WirelessDisplay.startFromTile(this);
            syncTile();
            return;
        }

        // Desktop isn't open yet: enable wireless display preference and launch Local Desktop.
        getSharedPreferences(SettingsActivity.PREFERENCES, MODE_PRIVATE)
                .edit()
                .putBoolean("wireless_display", true)
                .apply();
        Intent launch = getPackageManager().getLaunchIntentForPackage(getPackageName());
        if (launch != null) {
            launch.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
            if (Build.VERSION.SDK_INT >= 34) {
                PendingIntent pi = PendingIntent.getActivity(
                        this, 0, launch,
                        PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_IMMUTABLE);
                startActivityAndCollapse(pi);
            } else {
                startActivityAndCollapse(launch);
            }
        }
        syncTile();
    }

    private void syncTile() {
        Tile tile = getQsTile();
        if (tile == null) {
            return;
        }
        boolean active = WirelessDisplay.isRunning();
        tile.setState(active ? Tile.STATE_ACTIVE : Tile.STATE_INACTIVE);
        if (Build.VERSION.SDK_INT >= 29) {
            tile.setSubtitle(WirelessDisplay.tileSubtitle());
        }
        tile.updateTile();
    }
}
