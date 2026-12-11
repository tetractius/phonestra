package phonestra.spike;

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

/**
 * Phase 0 spike: computer -> phone image clipboard.
 *
 *   adb shell 'content write --uri content://phonestra.spike.clip/clip.png < /data/local/tmp/phonestra/test.png'
 *   adb shell content call --uri content://phonestra.spike.clip --method setClip --arg clip.png
 *
 * Then paste in any app: the clipboard grants that app read access to the URI.
 */
public final class ClipProvider extends ContentProvider {

    private static final String AUTHORITY = "phonestra.spike.clip";

    @Override
    public boolean onCreate() {
        return true;
    }

    private static void requireShell() {
        int uid = Binder.getCallingUid();
        if (uid != Process.SHELL_UID && uid != Process.ROOT_UID && uid != Process.myUid()) {
            throw new SecurityException("uid " + uid + " not allowed");
        }
    }

    private File fileFor(Uri uri) throws FileNotFoundException {
        String name = uri.getLastPathSegment();
        if (name == null || name.contains("/") || name.startsWith(".")) {
            throw new FileNotFoundException("bad name " + name);
        }
        return new File(getContext().getCacheDir(), name);
    }

    private static String mimeFor(String name) {
        String n = name.toLowerCase();
        if (n.endsWith(".png")) return "image/png";
        if (n.endsWith(".jpg") || n.endsWith(".jpeg")) return "image/jpeg";
        if (n.endsWith(".gif")) return "image/gif";
        if (n.endsWith(".webp")) return "image/webp";
        return "application/octet-stream";
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        File f = fileFor(uri);
        if (mode.contains("w")) {
            requireShell();
            return ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_WRITE_ONLY
                    | ParcelFileDescriptor.MODE_CREATE | ParcelFileDescriptor.MODE_TRUNCATE);
        }
        return ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY);
    }

    @Override
    public String getType(Uri uri) {
        String name = uri.getLastPathSegment();
        return name == null ? null : mimeFor(name);
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String selection, String[] selectionArgs, String sortOrder) {
        File f;
        try {
            f = fileFor(uri);
        } catch (FileNotFoundException e) {
            return null;
        }
        String[] cols = {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        MatrixCursor c = new MatrixCursor(cols, 1);
        c.addRow(new Object[] {f.getName(), f.length()});
        return c;
    }

    @Override
    public Bundle call(String method, String arg, Bundle extras) {
        requireShell();
        Bundle out = new Bundle();
        if ("setClip".equals(method)) {
            long token = Binder.clearCallingIdentity();
            try {
                Uri uri = new Uri.Builder().scheme("content").authority(AUTHORITY).appendPath(arg).build();
                Context ctx = getContext();
                ClipData clip = ClipData.newUri(ctx.getContentResolver(), "Phonestra", uri);
                ((ClipboardManager) ctx.getSystemService(Context.CLIPBOARD_SERVICE)).setPrimaryClip(clip);
                out.putString("result", "ok " + uri + " mimes=" + clip.getDescription());
            } catch (Throwable e) {
                out.putString("result", "error " + e);
            } finally {
                Binder.restoreCallingIdentity(token);
            }
        } else if ("setText".equals(method)) {
            long token = Binder.clearCallingIdentity();
            try {
                Context ctx = getContext();
                ((ClipboardManager) ctx.getSystemService(Context.CLIPBOARD_SERVICE))
                        .setPrimaryClip(ClipData.newPlainText("Phonestra", arg));
                out.putString("result", "ok text len " + (arg == null ? 0 : arg.length()));
            } catch (Throwable e) {
                out.putString("result", "error " + e);
            } finally {
                Binder.restoreCallingIdentity(token);
            }
        } else {
            out.putString("result", "error unknown method " + method);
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
