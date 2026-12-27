package io.github.localdesktop;

import android.app.Activity;
import android.content.res.AssetFileDescriptor;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.graphics.Point;
import android.net.Uri;
import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;
import android.provider.DocumentsContract.Root;
import android.provider.DocumentsProvider;

import java.io.File;
import java.io.FileNotFoundException;

/**
 * The home of the Linux user in Android's file picker. Only Android itself can ask for it, and it
 * passes on what the user chose. Documents are called by their path in Linux.
 */
public final class LinuxFiles extends DocumentsProvider {
    private static final String[] ROOT = {Root.COLUMN_ROOT_ID, Root.COLUMN_DOCUMENT_ID,
            Root.COLUMN_TITLE, Root.COLUMN_ICON, Root.COLUMN_FLAGS};
    private static final String[] DOCUMENT = {Document.COLUMN_DOCUMENT_ID,
            Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE, Document.COLUMN_SIZE,
            Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS};

    private static String authority(String packageName) {
        return packageName + ".documents";
    }

    /** There may be a user now. */
    static void changed(Activity activity) {
        Uri roots = DocumentsContract.buildRootsUri(authority(activity.getPackageName()));
        activity.getContentResolver().notifyChange(roots, null);
    }

    @Override
    public boolean onCreate() {
        System.loadLibrary("localdesktop");
        nativeStart(getContext().getFilesDir().getPath());
        return true;
    }

    @Override
    public Cursor queryRoots(String[] projection) {
        MatrixCursor roots = new MatrixCursor(projection == null ? ROOT : projection);
        String home = nativeHome();
        if (home != null) {
            roots.newRow()
                    .add(Root.COLUMN_ROOT_ID, "home")
                    .add(Root.COLUMN_DOCUMENT_ID, home)
                    .add(Root.COLUMN_TITLE, "Local Desktop")
                    .add(Root.COLUMN_ICON, getContext().getApplicationInfo().icon)
                    .add(Root.COLUMN_FLAGS, Root.FLAG_SUPPORTS_CREATE
                            | Root.FLAG_SUPPORTS_IS_CHILD | Root.FLAG_LOCAL_ONLY);
        }
        return roots;
    }

    @Override
    public Cursor queryDocument(String id, String[] projection) throws FileNotFoundException {
        MatrixCursor documents = new MatrixCursor(projection == null ? DOCUMENT : projection);
        add(documents, id, find(id));
        return documents;
    }

    @Override
    public Cursor queryChildDocuments(String folder, String[] projection, String order)
            throws FileNotFoundException {
        MatrixCursor documents = new MatrixCursor(projection == null ? DOCUMENT : projection);
        String[] names = find(folder).list();
        for (String name : names == null ? new String[0] : names) {
            String id = folder + "/" + name;
            String host = nativeHost(id);
            // Not those that lead nowhere.
            if (host != null && new File(host).exists()) {
                add(documents, id, new File(host));
            }
        }
        documents.setNotificationUri(getContext().getContentResolver(), children(folder));
        return documents;
    }

    @Override
    public ParcelFileDescriptor openDocument(String id, String mode, CancellationSignal signal)
            throws FileNotFoundException {
        return ParcelFileDescriptor.open(find(id), ParcelFileDescriptor.parseMode(mode));
    }

    @Override
    public AssetFileDescriptor openDocumentThumbnail(String id, Point size, CancellationSignal signal)
            throws FileNotFoundException {
        return new AssetFileDescriptor(openDocument(id, "r", signal), 0, find(id).length());
    }

    @Override
    public String createDocument(String folder, String type, String name)
            throws FileNotFoundException {
        String id = nativeCreate(folder, name, Document.MIME_TYPE_DIR.equals(type));
        if (id == null) {
            throw new FileNotFoundException(name);
        }
        getContext().getContentResolver().notifyChange(children(folder), null);
        return id;
    }

    /** Links may lead out of a folder that an app got. */
    @Override
    public boolean isChildDocument(String folder, String id) {
        String inside = nativeHost(folder);
        String host = nativeHost(id);
        return inside != null && host != null && host.startsWith(inside + "/");
    }

    private Uri children(String folder) {
        return DocumentsContract.buildChildDocumentsUri(authority(getContext().getPackageName()), folder);
    }

    private static File find(String id) throws FileNotFoundException {
        String host = nativeHost(id);
        if (host == null || !new File(host).exists()) {
            throw new FileNotFoundException(id);
        }
        return new File(host);
    }

    private static void add(MatrixCursor documents, String id, File file) {
        String name = id.substring(id.lastIndexOf('/') + 1);
        String type = file.isDirectory() ? Document.MIME_TYPE_DIR : ClipboardProvider.typeOf(name);
        int flags = file.isDirectory()
                ? Document.FLAG_DIR_SUPPORTS_CREATE : Document.FLAG_SUPPORTS_WRITE;
        if (type.startsWith("image/")) {
            flags |= Document.FLAG_SUPPORTS_THUMBNAIL;
        }
        documents.newRow()
                .add(Document.COLUMN_DOCUMENT_ID, id)
                .add(Document.COLUMN_DISPLAY_NAME, name)
                .add(Document.COLUMN_MIME_TYPE, type)
                .add(Document.COLUMN_SIZE, file.length())
                .add(Document.COLUMN_LAST_MODIFIED, file.lastModified())
                .add(Document.COLUMN_FLAGS, flags);
    }

    private static native void nativeStart(String filesDir);

    /** Null as long as Linux isn't installed. */
    private static native String nativeHome();

    /** Where this is on Android, or null if it isn't for other apps. */
    private static native String nativeHost(String path);

    /** Returns its path, which has a number if there was one of that name. */
    private static native String nativeCreate(String folder, String name, boolean isFolder);
}
