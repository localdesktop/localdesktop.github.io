package io.github.localdesktop;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.net.Uri;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.webkit.WebResourceRequest;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.PopupWindow;

/**
 * Shows the first-run setup progress (or unsupported-device page) in a fullscreen WebView on the
 * activity's UI thread. Android's WebView and PopupWindow must always be created and accessed on
 * the main UI thread; re-entering {@code show} on resume or screen rotation reuses the existing
 * WebView instead of spawning a duplicate one.
 */
public final class SetupWebView {
    private static Activity currentActivity;
    private static WebView webView;
    private static PopupWindow popup;
    private static String currentUrl;

    private SetupWebView() {}

    public static void show(final Activity activity, final String url) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                showOnUiThread(activity, url);
            }
        });
    }

    /** Closes the setup screen, once the desktop is ready to take over. */
    public static void hide(final Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                dismissCurrent();
            }
        });
    }

    private static void showOnUiThread(final Activity activity, final String url) {
        if (currentActivity == activity && webView != null && popup != null) {
            if (!url.equals(currentUrl)) {
                currentUrl = url;
                webView.loadUrl(url);
            }
            if (!popup.isShowing()) {
                attachPopup(activity, popup);
            }
            return;
        }

        dismissCurrent();

        currentActivity = activity;
        currentUrl = url;

        webView = new WebView(activity);
        webView.getSettings().setJavaScriptEnabled(true);
        webView.setBackgroundColor(0xff0e0f13);
        webView.setWebViewClient(new WebViewClient() {
            // The manual browses inside its frame; links that leave the page open in the browser,
            // so setup stays on screen.
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                if (!request.isForMainFrame()) {
                    return false;
                }
                Uri uri = request.getUrl();
                String scheme = uri.getScheme();
                if (!"http".equals(scheme) && !"https".equals(scheme)) {
                    return false;
                }
                try {
                    activity.startActivity(new Intent(Intent.ACTION_VIEW, uri));
                } catch (ActivityNotFoundException ignored) {
                    // No browser installed.
                }
                return true;
            }
        });
        webView.loadUrl(url);

        popup = new PopupWindow(
                webView,
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT);
        attachPopup(activity, popup);
    }

    private static void attachPopup(final Activity activity, final PopupWindow targetPopup) {
        final View decorView = activity.getWindow().getDecorView();
        decorView.post(new Runnable() {
            @Override
            public void run() {
                if (currentActivity != activity
                        || popup != targetPopup
                        || activity.isFinishing()
                        || activity.isDestroyed()
                        || targetPopup.isShowing()) {
                    return;
                }
                targetPopup.showAtLocation(decorView, Gravity.CENTER, 0, 0);
            }
        });
    }

    private static void dismissCurrent() {
        if (popup != null) {
            try {
                if (popup.isShowing()) {
                    popup.dismiss();
                }
            } catch (IllegalArgumentException ignored) {
                // Activity window was already detached.
            }
            popup = null;
        }
        if (webView != null) {
            webView.destroy();
            webView = null;
        }
        currentActivity = null;
        currentUrl = null;
    }
}
