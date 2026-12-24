package io.github.localdesktop;

import android.app.Activity;
import android.os.Build;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;

/** Without the bars of Android, always on, and with all keys. */
final class FullScreen {
    private FullScreen() {}

    static void enter(final Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                Window window = activity.getWindow();
                window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
                KeyboardShortcutsPrompt.capture(window);
                window.getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
            }
        });
    }

    /**
     * Android shows its bars over ours when a mouse rests at the upper or lower edge. We can hide
     * them again, but only those that are meant to stay.
     */
    static void setMouseAtEdge(final Activity activity, final boolean atEdge) {
        if (Build.VERSION.SDK_INT < 30) {
            return;
        }
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                View decor = activity.getWindow().getDecorView();
                final WindowInsetsController bars = decor.getWindowInsetsController();
                if (bars == null) {
                    return;
                }
                bars.setSystemBarsBehavior(atEdge
                        ? WindowInsetsController.BEHAVIOR_DEFAULT
                        : WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
                decor.setOnApplyWindowInsetsListener(!atEdge ? null : new View.OnApplyWindowInsetsListener() {
                    @Override
                    public WindowInsets onApplyWindowInsets(View view, WindowInsets insets) {
                        bars.hide(WindowInsets.Type.systemBars());
                        return view.onApplyWindowInsets(insets);
                    }
                });
            }
        });
    }
}
