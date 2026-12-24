package io.github.localdesktop;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ClipboardManager;
import android.content.ContentProvider;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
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
import android.provider.OpenableColumns;
import android.text.TextUtils;
import android.util.Log;
import android.view.DragAndDropPermissions;
import android.view.DragEvent;
import android.view.View;
import android.webkit.MimeTypeMap;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.LinkedHashSet;
import java.util.List;
import java.util.Locale;
import java.util.Set;

/**
 * Shares the clipboard, and what is dragged, with Linux. Android only passes on links to files, so
 * other apps get the files themselves from here.
 */
public final class ClipboardProvider extends ContentProvider {
    static void copyText(Activity activity, String text) {
        clipboard(activity).setPrimaryClip(ClipData.newPlainText(null, text));
    }

    static void copyPicture(Activity activity, String file) {
        clipboard(activity).setPrimaryClip(clip(activity, uris(activity, file)));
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
        activity.startActivity(Intent.createChooser(intent, null));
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

    private static void drop(final Activity activity, DragEvent event) {
        ClipData clip = event.getClipData();
        List<CharSequence> texts = new ArrayList<>();
        final List<Uri> uris = new ArrayList<>();
        for (int i = 0; clip != null && i < clip.getItemCount(); i++) {
            Uri uri = clip.getItemAt(i).getUri();
            if (uri == null) {
                texts.add(clip.getItemAt(i).coerceToText(activity));
            } else if ("content".equals(uri.getScheme()) && !String.valueOf(uri.getAuthority())
                    .endsWith(activity.getPackageName() + ".clipboard")) {
                // A link to a file only we can read may come from an app that wants it.
                uris.add(uri);
            }
        }
        final long received = nativeOnDrop(uris.isEmpty() ? TextUtils.join("\n", texts) : null);
        final DragAndDropPermissions permissions = activity.requestDragAndDropPermissions(event);
        // The app that has the files may take its time.
        new Thread() {
            @Override
            public void run() {
                ContentResolver resolver = activity.getContentResolver();
                List<String> names = new ArrayList<>();
                int[] files = new int[uris.size()];
                for (Uri uri : uris) {
                    try {
                        String name = name(resolver, uri);
                        files[names.size()] = resolver.openFileDescriptor(uri, "r").detachFd();
                        names.add(name);
                    } catch (IOException | RuntimeException e) {
                        Log.w("ClipboardProvider", "Failed to open a dropped file", e);
                    }
                }
                files = Arrays.copyOf(files, names.size());
                nativeOnOpened(received, TextUtils.join("\0", names), files);
                if (permissions != null) {
                    permissions.release();
                }
            }
        }.start();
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

    /** Hands over what is on the clipboard, unless it is a picture with more bytes than that. */
    static void paste(Activity activity, int limit) {
        System.loadLibrary("localdesktop");
        ClipData clip = clipboard(activity).getPrimaryClip();
        if (clip == null || clip.getItemCount() == 0) {
            return;
        }
        ClipData.Item item = clip.getItemAt(0);
        Uri uri = item.getUri();
        ContentResolver resolver = activity.getContentResolver();
        String mimeType = uri == null ? null : resolver.getType(uri);
        if (mimeType == null || !mimeType.startsWith("image/")) {
            // HTML, links and such as text, the way Android pastes them in a text field.
            byte[] text = item.coerceToText(activity).toString().getBytes(StandardCharsets.UTF_8);
            nativeOnPaste(null, text);
            return;
        }
        ByteArrayOutputStream picture = new ByteArrayOutputStream();
        try (InputStream input = resolver.openInputStream(uri)) {
            byte[] part = new byte[64 * 1024];
            for (int length; (length = input.read(part)) >= 0; ) {
                picture.write(part, 0, length);
                if (picture.size() > limit) {
                    return;
                }
            }
        } catch (IOException | SecurityException e) {
            Log.w("ClipboardProvider", "Failed to read a picture", e);
            return;
        }
        nativeOnPaste(mimeType, picture.toByteArray());
    }

    private static ClipboardManager clipboard(Activity activity) {
        return (ClipboardManager) activity.getSystemService(Context.CLIPBOARD_SERVICE);
    }

    private static native void nativeOnPaste(String mimeType, byte[] content);

    private static native void nativeOnDrag(int action, float x, float y, boolean flag);

    private static native long nativeOnDrop(String text);

    private static native void nativeOnOpened(long received, String names, int[] files);

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public String getType(Uri uri) {
        String name = uri.getLastPathSegment();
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
