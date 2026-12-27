package io.github.localdesktop;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ClipboardManager;
import android.content.ComponentName;
import android.content.ContentProvider;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Point;
import android.graphics.drawable.Drawable;
import android.net.Uri;
import android.os.Build;
import android.os.ParcelFileDescriptor;
import android.os.PersistableBundle;
import android.os.Process;
import android.provider.OpenableColumns;
import android.text.TextUtils;
import android.util.Log;
import android.view.DragAndDropPermissions;
import android.view.DragEvent;
import android.view.View;
import android.webkit.MimeTypeMap;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.ArrayList;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;

/**
 * Shares the clipboard, and what is dragged, with Linux. Android only passes on links to files, so
 * other apps get the files themselves from here.
 */
public final class ClipboardProvider extends ContentProvider {
    /** Marks what we copied ourselves since we were started. */
    private static final String OURS = "io.github.localdesktop.copied";
    /** `ClipDescription.EXTRA_IS_SENSITIVE`, which older versions ignore. */
    private static final String SECRET = "android.content.extra.IS_SENSITIVE";
    /** When what we saw last was copied. */
    private static long seen;
    private static ClipboardManager.OnPrimaryClipChangedListener listener;

    /** Files or else text, see `uris`. Without either, what we copied before goes away. */
    static void copy(Activity activity, String files, String text, String html, boolean secret) {
        ClipboardManager clipboard = clipboard(activity);
        if (files.isEmpty() && text.isEmpty()) {
            // Without the focus we can't tell whose it is.
            ClipDescription now = clipboard.getPrimaryClipDescription();
            if (now != null && !isOurs(now)) {
                return;
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                clipboard.clearPrimaryClip();
                return;
            }
        }
        ClipData clip = !files.isEmpty()
                ? clip(activity, uris(activity, files))
                : html.isEmpty()
                        ? ClipData.newPlainText(null, text)
                        : ClipData.newHtmlText(null, text, html);
        PersistableBundle extras = new PersistableBundle();
        extras.putInt(OURS, Process.myPid());
        extras.putBoolean(SECRET, secret);
        clip.getDescription().setExtras(extras);
        clipboard.setPrimaryClip(clip);
    }

    private static boolean isOurs(ClipDescription clip) {
        PersistableBundle extras = clip.getExtras();
        return extras != null && extras.getInt(OURS) == Process.myPid();
    }

    /** Tells what kind of thing was copied in Android. Only `read` shows a message to the user. */
    static synchronized void look(final Activity activity) {
        System.loadLibrary("localdesktop");
        if (listener == null) {
            // Other apps can also copy something while we are open.
            listener = new ClipboardManager.OnPrimaryClipChangedListener() {
                @Override
                public void onPrimaryClipChanged() {
                    look(activity);
                }
            };
            clipboard(activity).addPrimaryClipChangedListener(listener);
        }
        ClipDescription clip = clipboard(activity).getPrimaryClipDescription();
        if (clip == null) {
            // Or it is hidden, because another app has the focus.
            if (ExternalDisplay.hasFocus(activity)) {
                nativeOnLook(null, false);
            }
            return;
        }
        long time = Build.VERSION.SDK_INT >= Build.VERSION_CODES.O
                ? clip.getTimestamp()
                : System.currentTimeMillis();
        if (isOurs(clip) || time == seen) {
            return;
        }
        seen = time;
        String[] types = new String[clip.getMimeTypeCount()];
        for (int i = 0; i < types.length; i++) {
            types[i] = clip.getMimeType(i);
        }
        PersistableBundle extras = clip.getExtras();
        nativeOnLook(TextUtils.join("\0", types), extras != null && extras.getBoolean(SECRET));
    }

    /** Text, HTML, and what `open` returns for files. */
    static Object[] read(Activity activity) {
        ClipData clip = clipboard(activity).getPrimaryClip();
        List<CharSequence> texts = new ArrayList<>();
        List<Uri> uris = sort(activity, clip, texts);
        String html = "";
        for (int i = 0; clip != null && i < clip.getItemCount() && html.isEmpty(); i++) {
            String item = clip.getItemAt(i).getHtmlText();
            html = item == null ? "" : item;
        }
        int[] files = new int[uris.size()];
        return new Object[]{
                TextUtils.join("\n", texts), html, open(activity, uris, "r", files), files};
    }

    /** `files` are paths with null characters in between. Only who gets a link can read a file. */
    private static ArrayList<Uri> uris(Activity activity, String files) {
        ArrayList<Uri> uris = new ArrayList<>();
        for (String file : files.split("\0")) {
            uris.add(new Uri.Builder().scheme("content")
                    .authority(activity.getPackageName() + ".clipboard").path(file).build());
        }
        return uris;
    }

    private static ClipData clip(Activity activity, List<Uri> uris) {
        Set<String> mimeTypes = new LinkedHashSet<>();
        for (Uri uri : uris) {
            mimeTypes.add(activity.getContentResolver().getType(uri));
        }
        mimeTypes.add(ClipDescription.MIMETYPE_TEXT_URILIST);
        ClipData clip = new ClipData(
                null, mimeTypes.toArray(new String[0]), new ClipData.Item(uris.get(0)));
        for (Uri uri : uris.subList(1, uris.size())) {
            clip.addItem(new ClipData.Item(uri));
        }
        return clip;
    }

    static void share(Activity activity, String files) {
        ArrayList<Uri> uris = uris(activity, files);
        ClipData clip = clip(activity, uris);
        ClipDescription types = clip.getDescription();
        Intent intent = new Intent(Intent.ACTION_SEND);
        intent.setClipData(clip);
        intent.putExtra(Intent.EXTRA_STREAM, uris.get(0));
        if (uris.size() > 1) {
            intent.setAction(Intent.ACTION_SEND_MULTIPLE);
            intent.putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris);
        }
        // One type, and that of all links.
        intent.setType(types.getMimeTypeCount() == 2 ? types.getMimeType(0) : "*/*");
        intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
        choose(activity, intent);
    }

    /** Our own app is no choice. */
    private static void choose(Activity activity, Intent intent) {
        ComponentName[] ours = {new ComponentName(activity, BridgeActivity.class)};
        activity.startActivity(Intent.createChooser(intent, null)
                .putExtra(Intent.EXTRA_EXCLUDE_COMPONENTS, ours));
    }

    static void openFile(Activity activity, String file) {
        Uri uri = uris(activity, file).get(0);
        start(activity, new Intent(Intent.ACTION_VIEW)
                .setDataAndType(uri, typeOf(file))
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION));
    }

    static void openLink(Activity activity, String link) {
        boolean isMail = link.startsWith("mailto:");
        String action = isMail ? Intent.ACTION_SENDTO : Intent.ACTION_VIEW;
        start(activity, new Intent(action, Uri.parse(link)));
    }

    /** Opens the only app for this, or the one the user chose once and for all. Or lets him choose. */
    private static void start(Activity activity, Intent intent) {
        PackageManager packages = activity.getPackageManager();
        int flags = PackageManager.MATCH_DEFAULT_ONLY;
        ResolveInfo chosen = packages.resolveActivity(intent, flags);
        List<ComponentName> apps = new ArrayList<>();
        for (ResolveInfo it : packages.queryIntentActivities(intent, flags)) {
            ComponentName app = new ComponentName(it.activityInfo.packageName, it.activityInfo.name);
            if (app.getPackageName().equals(activity.getPackageName())) {
                continue;
            }
            // Without a choice that is Android's own page that asks for it.
            if (chosen != null && app.getClassName().equals(chosen.activityInfo.name)) {
                apps.clear();
                apps.add(app);
                break;
            }
            apps.add(app);
        }
        if (apps.size() == 1) {
            activity.startActivity(AndroidApps.beside(activity, intent.setComponent(apps.get(0))));
        } else {
            // Not next to us: Android's page would be in the way, and leaves half of the screen black.
            choose(activity, intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        }
    }

    /** Android goes on with it, while the finger or the button is still down. */
    static void drag(final Activity activity, final String files, final String text) {
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                View view = activity.getWindow().getDecorView();
                ClipData clip = files.isEmpty()
                        ? ClipData.newPlainText(null, text)
                        : clip(activity, uris(activity, files));
                int flags = View.DRAG_FLAG_GLOBAL | View.DRAG_FLAG_GLOBAL_URI_READ;
                boolean started = false;
                try {
                    started = view.startDragAndDrop(clip, new Shadow(activity, clip), null, flags);
                } catch (RuntimeException e) {
                    Log.w("ClipboardProvider", "Failed to drag", e);
                }
                if (!started) {
                    nativeOnDrag(DragEvent.ACTION_DRAG_ENDED, 0, 0, false);
                }
            }
        });
    }

    /** The icon of what is dragged, and how many there are. */
    private static final class Shadow extends View.DragShadowBuilder {
        private final Drawable icon;
        private final String count;
        private final int size;
        private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);

        Shadow(Activity activity, ClipData clip) {
            icon = Build.VERSION.SDK_INT < Build.VERSION_CODES.Q
                    ? activity.getApplicationInfo().loadIcon(activity.getPackageManager())
                    : activity.getContentResolver()
                            .getTypeInfo(clip.getDescription().getMimeType(0))
                            .getIcon()
                            .loadDrawable(activity);
            count = clip.getItemCount() > 1 ? String.valueOf(clip.getItemCount()) : "";
            size = (int) (64 * activity.getResources().getDisplayMetrics().density);
        }

        @Override
        public void onProvideShadowMetrics(Point shadow, Point touch) {
            shadow.set(size, size);
            touch.set(size / 2, size / 2);
        }

        @Override
        public void onDrawShadow(Canvas canvas) {
            icon.setBounds(0, 0, size, size);
            icon.draw(canvas);
            if (!count.isEmpty()) {
                float radius = size / 6f;
                canvas.drawCircle(size - radius, radius, radius, paint);
                paint.setColor(Color.WHITE);
                paint.setTextSize(radius * 1.2f);
                paint.setTextAlign(Paint.Align.CENTER);
                canvas.drawText(count, size - radius, radius * 1.4f, paint);
            }
        }
    }

    static void receiveDrags(final Activity activity) {
        System.loadLibrary("localdesktop");
        activity.getWindow().getDecorView().setOnDragListener(new View.OnDragListener() {
            @Override
            public boolean onDrag(View view, DragEvent event) {
                ClipDescription types = event.getClipDescription();
                boolean flag = event.getAction() == DragEvent.ACTION_DRAG_ENDED
                        ? event.getResult()
                        : types != null && types.hasMimeType("text/*");
                if (event.getAction() == DragEvent.ACTION_DROP) {
                    drop(activity, event);
                } else {
                    nativeOnDrag(event.getAction(), event.getX(), event.getY(), flag);
                }
                return true;
            }
        });
    }

    /** Returns the files in there. Everything else goes to `texts`. */
    private static List<Uri> sort(Activity activity, ClipData clip, List<CharSequence> texts) {
        List<Uri> uris = new ArrayList<>();
        for (int i = 0; clip != null && i < clip.getItemCount(); i++) {
            Uri uri = clip.getItemAt(i).getUri();
            if (uri == null || !"content".equals(uri.getScheme())) {
                texts.add(clip.getItemAt(i).coerceToText(activity));
            } else if (isForeign(activity, uri) || String.valueOf(uri.getPath())
                    .startsWith(activity.getFilesDir() + "/clipboard.")) {
                // A link to a file only we can read may come from an app that wants it. Not that of
                // a picture we copied, which is all that is left of it after a restart.
                uris.add(uri);
            } else {
                texts.add(clip.getItemAt(i).coerceToText(activity));
            }
        }
        return uris;
    }

    static boolean isForeign(Context context, Uri uri) {
        return "content".equals(uri.getScheme())
                && !String.valueOf(uri.getAuthority()).contains(context.getPackageName() + ".");
    }

    private static void drop(final Activity activity, DragEvent event) {
        List<CharSequence> texts = new ArrayList<>();
        List<Uri> uris = sort(activity, event.getClipData(), texts);
        long received = nativeOnDrop(uris.isEmpty() ? TextUtils.join("\n", texts) : null);
        final DragAndDropPermissions permissions = activity.requestDragAndDropPermissions(event);
        open(activity, uris, "r", received, new Runnable() {
            @Override
            public void run() {
                if (permissions != null) {
                    permissions.release();
                }
            }
        });
    }

    /** Opens files of other apps for Linux, which finds them at {@code received}. */
    static void open(final Context context, final List<Uri> uris, final String mode,
            final long received, final Runnable then) {
        new Thread() {
            @Override
            public void run() {
                int[] files = new int[uris.size()];
                nativeOnOpened(received, open(context, uris, mode, files), files);
                then.run();
            }
        }.start();
    }

    /**
     * Fills `files` with descriptors, or -1 for those that can't be opened. Returns their names
     * with null characters in between. The app that has them may take its time.
     */
    private static String open(Context context, List<Uri> uris, String mode, int[] files) {
        ContentResolver resolver = context.getContentResolver();
        String[] names = new String[files.length];
        for (int i = 0; i < files.length; i++) {
            files[i] = -1;
            names[i] = "";
            try {
                names[i] = name(resolver, uris.get(i));
                ParcelFileDescriptor file = resolver.openFileDescriptor(uris.get(i), mode);
                files[i] = (mode.equals("w") ? pour(file) : file).detachFd();
            } catch (IOException | RuntimeException e) {
                Log.w("ClipboardProvider", "Failed to open a file", e);
            }
        }
        return TextUtils.join("\0", names);
    }

    /**
     * What gets written to the result ends up in this file. Its app only gets to know that it is
     * complete if we close it here, and may upload it then.
     */
    private static ParcelFileDescriptor pour(final ParcelFileDescriptor file) throws IOException {
        final ParcelFileDescriptor[] pipe = ParcelFileDescriptor.createPipe();
        new Thread() {
            @Override
            public void run() {
                try (InputStream input = new ParcelFileDescriptor.AutoCloseInputStream(pipe[0]);
                        OutputStream output = new ParcelFileDescriptor.AutoCloseOutputStream(file)) {
                    byte[] part = new byte[64 * 1024];
                    for (int length; (length = input.read(part)) >= 0; ) {
                        output.write(part, 0, length);
                    }
                } catch (IOException e) {
                    Log.w("ClipboardProvider", "Failed to write a file", e);
                }
            }
        }.start();
        return pipe[1];
    }

    private static String name(ContentResolver resolver, Uri uri) {
        String[] columns = {OpenableColumns.DISPLAY_NAME};
        try (Cursor cursor = resolver.query(uri, columns, null, null, null)) {
            if (cursor != null && cursor.moveToFirst() && cursor.getString(0) != null) {
                return cursor.getString(0);
            }
        }
        return String.valueOf(uri.getLastPathSegment());
    }

    private static ClipboardManager clipboard(Activity activity) {
        return (ClipboardManager) activity.getSystemService(Context.CLIPBOARD_SERVICE);
    }

    private static native void nativeOnLook(String types, boolean secret);

    private static native void nativeOnDrag(int action, float x, float y, boolean flag);

    private static native long nativeOnDrop(String text);

    /** Without {@code names} there won't be any files. */
    static native void nativeOnOpened(long received, String names, int[] files);

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public String getType(Uri uri) {
        return typeOf(uri.getLastPathSegment());
    }

    static String typeOf(String name) {
        String extension = name.substring(name.lastIndexOf('.') + 1).toLowerCase(Locale.ROOT);
        String type = MimeTypeMap.getSingleton().getMimeTypeFromExtension(extension);
        return type == null ? "application/octet-stream" : type;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!"r".equals(mode)) {
            throw new SecurityException("ClipboardProvider is read-only");
        }
        return ParcelFileDescriptor.open(
                new File(uri.getPath()), ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public Cursor query(
            Uri uri,
            String[] projection,
            String selection,
            String[] selectionArgs,
            String sortOrder) {
        String[] columns = projection != null
                ? projection
                : new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        MatrixCursor cursor = new MatrixCursor(columns, 1);
        MatrixCursor.RowBuilder row = cursor.newRow();
        for (String column : columns) {
            if (OpenableColumns.DISPLAY_NAME.equals(column)) {
                row.add(uri.getLastPathSegment());
            } else if (OpenableColumns.SIZE.equals(column)) {
                row.add(new File(uri.getPath()).length());
            } else {
                row.add(null);
            }
        }
        return cursor;
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        throw new UnsupportedOperationException();
    }

    @Override
    public int delete(Uri uri, String selection, String[] selectionArgs) {
        throw new UnsupportedOperationException();
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] selectionArgs) {
        throw new UnsupportedOperationException();
    }
}
