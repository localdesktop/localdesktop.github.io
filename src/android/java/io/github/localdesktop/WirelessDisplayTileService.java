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
        if (WirelessDisplay.running) {
            WirelessDisplay.nativeStop();
        } else if (WirelessDisplay.activity != null) {
            WirelessDisplay.open(WirelessDisplay.activity);
        } else {
            startWithDesktop();
        }
        syncTile();
    }

    /** The desktop isn't open yet. */
    private void startWithDesktop() {
        WirelessDisplay.opensWithDesktop = true;
        Intent launch = getPackageManager().getLaunchIntentForPackage(getPackageName());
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

    private void syncTile() {
        Tile tile = getQsTile();
        if (tile == null) {
            return;
        }
        tile.setState(WirelessDisplay.running ? Tile.STATE_ACTIVE : Tile.STATE_INACTIVE);
        if (Build.VERSION.SDK_INT >= 29) {
            tile.setSubtitle(!WirelessDisplay.running ? "Off"
                    : WirelessDisplay.clientConnected ? WirelessDisplay.streamSize()
                    : "PIN " + WirelessDisplay.pairingPin);
        }
        tile.updateTile();
    }
}
