package io.filtri.phonestra.clipboard;

import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.Binder;
import android.os.Bundle;
import android.os.ParcelFileDescriptor;
import android.os.Process;
import android.provider.OpenableColumns;

import java.io.File;
import java.io.FileNotFoundException;
import java.util.List;
import java.util.Locale;

/**
 * The computer's clipboard image on the phone (Phase 3, D-021). Holds exactly one image,
 * `clip.<ext>`, replaced on each set:
 *
 *   openFile(content://io.filtri.phonestra.clipboard.provider/clip.png, "wt")   shell only
 *   call("setClip", "image/png")                                                  shell only
 *
 * setClip puts `ClipData.newUri(…, "Phonestra", uri)` on the clipboard as this app, so the
 * clipboard can grant read access to the app that pastes. Reads otherwise need the
 * signature-level READ_CLIP permission. The phone helper skips clips from this authority, which
 * is how images never loop back to the computer.
 */
public final class ClipProvider extends ContentProvider {

    static final String AUTHORITY = "io.filtri.phonestra.clipboard.provider";
    static final String LABEL = "Phonestra";
    private static final String PREFIX = "clip.";
    /** extension, mime: the image types served (the helper's Clipboard.extensionFor agrees). */
    private static final String[][] TYPES = {
        {"png", "image/png"},
        {"jpg", "image/jpeg"},
        {"gif", "image/gif"},
        {"webp", "image/webp"},
        {"bmp", "image/bmp"},
        {"heic", "image/heic"},
        {"heif", "image/heif"},
        {"tiff", "image/tiff"},
        {"avif", "image/avif"},
    };

    @Override
    public boolean onCreate() {
        return true;
    }

    /** The shell user (the helper, `adb shell`), root, or this app itself. */
    private static void requireShell() {
        int uid = Binder.getCallingUid();
        if (uid != Process.SHELL_UID && uid != Process.ROOT_UID && uid != Process.myUid()) {
            throw new SecurityException("uid " + uid + " may not change the Phonestra clipboard");
        }
    }

    private File dir() {
        File dir = new File(getContext().getNoBackupFilesDir(), "clip");
        dir.mkdirs();
        return dir;
    }

    private static String mimeForExtension(String extension) {
        for (String[] t : TYPES) {
            if (t[0].equals(extension)) {
                return t[1];
            }
        }
        return null;
    }

    private static String extensionForMime(String mime) {
        String m = mime == null ? "" : mime.toLowerCase(Locale.ROOT);
        if (m.equals("image/jpg")) {
            m = "image/jpeg";
        }
        for (String[] t : TYPES) {
            if (t[1].equals(m)) {
                return t[0];
            }
        }
        return null;
    }

    /** `clip.<known ext>`, the only names served; else null. */
    private static String nameOf(Uri uri) {
        if (!AUTHORITY.equals(uri.getAuthority())) {
            return null;
        }
        List<String> segments = uri.getPathSegments();
        if (segments.size() != 1) {
            return null;
        }
        String name = segments.get(0);
        if (!name.startsWith(PREFIX) || mimeForExtension(name.substring(PREFIX.length())) == null) {
            return null;
        }
        return name;
    }

    private File fileFor(Uri uri) throws FileNotFoundException {
        String name = nameOf(uri);
        if (name == null) {
            throw new FileNotFoundException("no such clip: " + uri);
        }
        return new File(dir(), name);
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        File file = fileFor(uri);
        if (mode.indexOf('w') >= 0 || mode.indexOf('a') >= 0 || mode.indexOf('+') >= 0) {
            requireShell();
            synchronized (this) {
                // One image only. Unlinking (instead of truncating) keeps a paste that is still
                // reading the previous image intact.
                File[] old = dir().listFiles();
                if (old != null) {
                    for (File f : old) {
                        f.delete();
                    }
                }
                return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_WRITE_ONLY
                        | ParcelFileDescriptor.MODE_CREATE | ParcelFileDescriptor.MODE_TRUNCATE);
            }
        }
        if (!file.isFile()) {
            throw new FileNotFoundException("no such clip: " + uri);
        }
        return ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public String getType(Uri uri) {
        String name = nameOf(uri);
        return name == null ? null : mimeForExtension(name.substring(PREFIX.length()));
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String selection, String[] selectionArgs, String sortOrder) {
        File file;
        try {
            file = fileFor(uri);
        } catch (FileNotFoundException e) {
            return null;
        }
        String[] columns = projection != null ? projection : new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        MatrixCursor cursor = new MatrixCursor(columns, 1);
        if (!file.isFile()) {
            return cursor;
        }
        Object[] row = new Object[columns.length];
        for (int i = 0; i < columns.length; i++) {
            if (OpenableColumns.DISPLAY_NAME.equals(columns[i])) {
                row[i] = file.getName();
            } else if (OpenableColumns.SIZE.equals(columns[i])) {
                row[i] = file.length();
            }
        }
        cursor.addRow(row);
        return cursor;
    }

    /** `setClip` with the image's mime type as `arg`: answers {ok: boolean, message: String}. */
    @Override
    public Bundle call(String method, String arg, Bundle extras) {
        requireShell();
        Bundle out = new Bundle();
        if (!"setClip".equals(method)) {
            out.putBoolean("ok", false);
            out.putString("message", "unknown method " + method);
            return out;
        }
        String extension = extensionForMime(arg);
        File file = extension == null ? null : new File(dir(), PREFIX + extension);
        if (file == null || !file.isFile() || file.length() == 0) {
            out.putBoolean("ok", false);
            out.putString("message", "no image of type " + arg + " was written");
            return out;
        }
        long token = Binder.clearCallingIdentity();
        try {
            Context context = getContext();
            Uri uri = new Uri.Builder().scheme("content").authority(AUTHORITY).appendPath(PREFIX + extension).build();
            ClipData clip = ClipData.newUri(context.getContentResolver(), LABEL, uri);
            ((ClipboardManager) context.getSystemService(Context.CLIPBOARD_SERVICE)).setPrimaryClip(clip);
            out.putBoolean("ok", true);
            out.putString("message", "clip set: " + clip.getDescription().getMimeType(0) + ", " + file.length() + " bytes");
        } catch (Throwable e) {
            out.putBoolean("ok", false);
            out.putString("message", String.valueOf(e));
        } finally {
            Binder.restoreCallingIdentity(token);
        }
        return out;
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        return null;
    }

    @Override
    public int delete(Uri uri, String selection, String[] selectionArgs) {
        return 0;
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] selectionArgs) {
        return 0;
    }
}
