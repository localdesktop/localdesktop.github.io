package io.github.localdesktop;

import android.app.Activity;
import android.app.Dialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.res.Configuration;
import android.net.Uri;
import android.view.View;
import android.view.Window;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.webkit.WebMessage;
import android.webkit.WebMessagePort;
import android.webkit.WebResourceRequest;
import android.webkit.WebView;
import android.webkit.WebViewClient;

/**
 * Shows the first-run setup (or the unsupported-device page) in a fullscreen WebView. It is in a
 * dialog, because the activity's own window belongs to native code and draws no views. Called
 * again whenever the user comes back to the app.
 */
public final class SetupWebView {
    static {
        System.loadLibrary("localdesktop");
    }

    private static WebView webView;
    private static Dialog dialog;
    /** Our end of the channel to the page, once that is open. */
    private static WebMessagePort port;

    private SetupWebView() {}

    /** `page` is one of the app's assets, with its query. */
    public static void show(final Activity activity, final String page) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (dialog == null && !activity.isFinishing()) {
                    open(activity, page);
                }
            }
        });
    }

    /** Tells the setup screen something, once it said that it is open. */
    public static void send(Activity activity, final String message) {
        // `runOnUiThread` would let the answer to a message overtake what waits already.
        webView.post(new Runnable() {
            @Override
            public void run() {
                port.postMessage(new WebMessage(message));
            }
        });
    }

    /** Closes the setup screen, once the desktop is ready to take over. */
    public static void hide(final Activity activity) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                if (dialog != null) {
                    dialog.dismiss();
                    webView.destroy();
                    dialog = null;
                    webView = null;
                    port = null;
                }
            }
        });
    }

    private static void open(final Activity activity, String page) {
        webView = new WebView(activity) {
            /** At another density the page only gets its new width with another size. */
            @Override
            protected void onConfigurationChanged(Configuration config) {
                super.onConfigurationChanged(config);
                post(new Runnable() {
                    @Override
                    public void run() {
                        layout(getLeft(), getTop(), getRight(), getBottom() - 1);
                        requestLayout();
                    }
                });
            }
        };
        webView.getSettings().setJavaScriptEnabled(true);
        webView.setBackgroundColor(0xffcfd2dd);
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

            /**
             * Only the page gets the channel, unlike a JavaScript interface, which the frame with
             * the manual would see too.
             */
            @Override
            public void onPageFinished(WebView view, String url) {
                if (port != null) {
                    return;
                }
                WebMessagePort[] ports = view.createWebMessageChannel();
                port = ports[0];
                port.setWebMessageCallback(new WebMessagePort.WebMessageCallback() {
                    @Override
                    public void onMessage(WebMessagePort port, WebMessage message) {
                        nativeOnMessage(message.getData());
                    }
                });
                WebMessage theirs = new WebMessage("", new WebMessagePort[] {ports[1]});
                view.postWebMessage(theirs, Uri.parse("*"));
            }
        });
        webView.loadUrl("file:///android_asset/" + page);

        dialog = new Dialog(activity, android.R.style.Theme_Light_NoTitleBar);
        dialog.setCancelable(false);
        dialog.setContentView(webView);
        Window window = dialog.getWindow();
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        window.getDecorView().setSystemUiVisibility(
                activity.getWindow().getDecorView().getSystemUiVisibility());
        // The page ends above the keyboard. Android 15 no longer does that by itself.
        ((View) webView.getParent()).setOnApplyWindowInsetsListener(new View.OnApplyWindowInsetsListener() {
            @Override
            public WindowInsets onApplyWindowInsets(View view, WindowInsets insets) {
                view.setPadding(0, 0, 0, insets.getSystemWindowInsetBottom());
                return insets;
            }
        });
        // After a touch, Android gives no view the focus by itself, and typing would be lost.
        webView.requestFocus();
        dialog.show();
    }

    private static native void nativeOnMessage(String message);
}
