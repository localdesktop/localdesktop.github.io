package io.github.localdesktop;

import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.net.Uri;
import android.os.Bundle;
import android.os.SystemClock;
import android.provider.Settings;
import android.text.TextUtils;
import android.util.Log;

import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/**
 * Takes what other apps share, and the answers of Android, which only an activity gets. That of the
 * desktop can't, because it is Android's own. Nothing of this one can be seen.
 */
public final class BridgeActivity extends Activity {
    static {
        System.loadLibrary("localdesktop");
    }

    private static final int READ = 0;
    private static final int WRITE = 1;

    /** What the desktop wants to know. Other apps start this too, so it doesn't come with the intent. */
    private static String permission;
    private static Intent question;
    private static long received;

    private long start;

    /** Asks for a permission. */
    static void ask(Activity activity, String permission) {
        BridgeActivity.permission = permission;
        activity.startActivity(new Intent(activity, BridgeActivity.class));
    }

    /** Lets the user choose files of other apps, for {@code nativeOnOpened}. */
    static void pick(Activity activity, long received) {
        ask(activity, received, new Intent(Intent.ACTION_OPEN_DOCUMENT)
                .setType("*/*")
                .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true));
    }

    /** Lets the user choose where in other apps to put a new file. */
    static void create(Activity activity, long received, String name) {
        ask(activity, received, new Intent(Intent.ACTION_CREATE_DOCUMENT)
                .setType(ClipboardProvider.typeOf(name))
                .putExtra(Intent.EXTRA_TITLE, name));
    }

    private static void ask(Activity activity, long received, Intent question) {
        // Whoever waits for the one before gets nothing.
        ClipboardProvider.nativeOnOpened(BridgeActivity.received, null, null);
        BridgeActivity.received = received;
        BridgeActivity.question = question.addCategory(Intent.CATEGORY_OPENABLE);
        activity.startActivity(new Intent(activity, BridgeActivity.class));
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        if (savedInstanceState != null) {
            return;
        }
        if (permission != null) {
            start = SystemClock.uptimeMillis();
            requestPermissions(new String[] {permission}, 0);
            permission = null;
        } else if (question != null) {
            Intent intent = question;
            question = null;
            try {
                boolean writes = Intent.ACTION_CREATE_DOCUMENT.equals(intent.getAction());
                startActivityForResult(intent, writes ? WRITE : READ);
            } catch (ActivityNotFoundException e) {
                onActivityResult(READ, RESULT_CANCELED, null);
            }
        } else if (Intent.ACTION_MAIN.equals(getIntent().getAction())) {
            nativeOnNotice(getIntent().getIntExtra(Notices.ID, 0));
            openDesktop();
            finish();
        } else {
            take(getIntent());
        }
    }

    private void openDesktop() {
        startActivity(getPackageManager().getLaunchIntentForPackage(getPackageName()));
    }

    @Override
    public void onRequestPermissionsResult(int code, String[] permissions, int[] results) {
        boolean denied = results.length > 0 && results[0] != PackageManager.PERMISSION_GRANTED;
        // Android doesn't ask again after the user said no twice, and answers by itself.
        if (denied && SystemClock.uptimeMillis() - start < 400
                && !shouldShowRequestPermissionRationale(permissions[0])) {
            Bridges.open(this, Settings.ACTION_APPLICATION_DETAILS_SETTINGS);
        }
        finish();
    }

    @Override
    protected void onActivityResult(int code, int result, Intent data) {
        long received = BridgeActivity.received;
        BridgeActivity.received = 0;
        if (received == 0 || result != RESULT_OK || data == null) {
            ClipboardProvider.nativeOnOpened(received, null, null);
            finish();
            return;
        }
        List<Uri> uris = new ArrayList<>();
        ClipData clip = data.getClipData();
        for (int i = 0; clip != null && i < clip.getItemCount(); i++) {
            uris.add(clip.getItemAt(i).getUri());
        }
        if (uris.isEmpty()) {
            uris.add(data.getData());
        }
        open(uris, code == WRITE ? "w" : "r", received);
    }

    private void take(Intent intent) {
        boolean opens = Intent.ACTION_VIEW.equals(intent.getAction());
        List<Object> all = new ArrayList<>();
        CharSequence text = null;
        try {
            text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
            Object files = opens ? intent.getData() : intent.getExtras().get(Intent.EXTRA_STREAM);
            all.addAll(files instanceof List ? (List<?>) files : Collections.singletonList(files));
        } catch (RuntimeException e) {
            // Other apps can put anything there, and Linux must not end because of it.
            Log.w("BridgeActivity", "Failed to read what is shared", e);
        }
        List<Uri> uris = new ArrayList<>();
        for (Object it : all) {
            if (it instanceof Uri && ClipboardProvider.isForeign(this, (Uri) it)) {
                uris.add((Uri) it);
            }
        }
        if (uris.isEmpty() && text == null) {
            finish();
            return;
        }
        openDesktop();
        if (!TextUtils.isEmpty(text)) {
            // From there Linux gets it like everything that is copied.
            getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText(null, text));
        }
        if (uris.isEmpty()) {
            nativeOnShared(text.toString(), opens);
            finish();
        } else {
            open(uris, "r", nativeOnShared(null, opens));
        }
    }

    /** The right to these ends with this activity. */
    private void open(List<Uri> uris, String mode, long received) {
        ClipboardProvider.open(this, uris, mode, received, new Runnable() {
            @Override
            public void run() {
                finish();
            }
        });
    }

    private static native void nativeOnNotice(int id);

    /** {@code text} is null for files. Returns where {@code nativeOnOpened} puts those. */
    private static native long nativeOnShared(String text, boolean opens);
}
