package io.filtri.phonestra.helper;

import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ClipboardManager;
import android.content.ContentResolver;
import android.content.Context;
import android.net.Uri;
import android.os.Bundle;

import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Image clips, both ways (D-021).
 * - Phone → computer: a clipboard listener (on the main Looper) hands each change to a worker
 *   thread, which reads image clips through the clipboard's URI grant (as com.android.shell) and
 *   sends CLIP_IMAGE. Clips from the companion APK's provider are ours: never sent back.
 * - Computer → phone: the bytes go into the companion APK's provider (`clip.<ext>`), then its
 *   `call("setClip", mime)` puts that URI on the clipboard as the APK, which can grant it to
 *   whichever app pastes.
 * While the phone is locked the clipboard reads as null: nothing happens, nothing is logged.
 */
final class Clipboard {

    /** The companion APK's provider (android/clipboard/AndroidManifest.xml). */
    static final String AUTHORITY = "io.filtri.phonestra.clipboard.provider";

    private static final ExecutorService WORKER = Executors.newSingleThreadExecutor();
    private static ClipboardManager manager;
    /** The last clip sent, as (URI, clip timestamp): One UI reports one change twice. */
    private static Uri lastUri;
    private static long lastTimestamp = Long.MIN_VALUE;

    private Clipboard() {
    }

    /** Must run on the main (Looper) thread. */
    static void start() {
        manager = (ClipboardManager) FakeContext.get().getSystemService(Context.CLIPBOARD_SERVICE);
        if (manager == null) {
            Main.log("WARN: no clipboard manager on this phone; images are not synchronised");
            return;
        }
        manager.addPrimaryClipChangedListener(new ClipboardManager.OnPrimaryClipChangedListener() {
            @Override
            public void onPrimaryClipChanged() {
                WORKER.execute(new Runnable() {
                    @Override
                    public void run() {
                        onClipChanged();
                    }
                });
            }
        });
        // Start the companion APK's provider now and keep a reference while we run: a cold start
        // of its process would otherwise delay the first image from the computer.
        WORKER.execute(new Runnable() {
            @Override
            public void run() {
                if (FakeContext.acquireExternal(AUTHORITY) == null) {
                    Main.log("WARN: the companion APK's provider " + AUTHORITY + " is not available");
                }
            }
        });
    }

    private static void onClipChanged() {
        ClipData clip;
        try {
            clip = manager.getPrimaryClip();
        } catch (Throwable e) {
            Main.debug("clipboard read failed: " + e);
            return;
        }
        if (clip == null || clip.getItemCount() == 0) {
            return; // empty, or the phone is locked
        }
        ClipDescription description = clip.getDescription();
        Uri uri = clip.getItemAt(0).getUri();
        if (uri == null || !ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())) {
            return; // text, intent, …
        }
        if (AUTHORITY.equals(uri.getAuthority())) {
            return; // our own clip (computer → phone): never echoed
        }
        long timestamp = description.getTimestamp();
        if (uri.equals(lastUri) && timestamp == lastTimestamp) {
            return;
        }
        String mime = imageMime(description, uri);
        if (mime == null) {
            return;
        }
        lastUri = uri;
        lastTimestamp = timestamp;
        byte[][] holder = new byte[1][];
        int length;
        try {
            length = readAll(uri, holder);
        } catch (Throwable e) {
            Main.log("WARN: could not read the clipboard image (" + mime + "): " + e);
            return;
        }
        if (length < 0) {
            String message = "the phone's clipboard image is larger than " + Main.MAX_IMAGE_BYTES / (1024 * 1024) + " MB; not sent";
            Main.log(message);
            Main.result(Main.CLIP_IMAGE, false, message);
            return;
        }
        Main.sendClipImage(mime, holder[0], length);
        Main.log("clipboard image sent: " + mime + ", " + length + " bytes");
    }

    /** The clip's image type: a concrete image/* in its description, else the provider's answer. */
    private static String imageMime(ClipDescription description, Uri uri) {
        for (int i = 0; i < description.getMimeTypeCount(); i++) {
            String m = description.getMimeType(i).toLowerCase(Locale.ROOT);
            if (m.startsWith("image/") && !m.equals("image/*")) {
                return m;
            }
        }
        if (!description.hasMimeType("image/*")) {
            return null;
        }
        try {
            String m = FakeContext.get().getContentResolver().getType(uri);
            return m != null && m.toLowerCase(Locale.ROOT).startsWith("image/") ? m.toLowerCase(Locale.ROOT) : null;
        } catch (Throwable e) {
            return null;
        }
    }

    /** Reads the URI into holder[0]; returns the length, or -1 if it exceeds the limit. */
    private static int readAll(Uri uri, byte[][] holder) throws IOException {
        InputStream in = FakeContext.get().getContentResolver().openInputStream(uri);
        if (in == null) {
            throw new FileNotFoundException("no stream for the clip");
        }
        try {
            byte[] buffer = new byte[256 * 1024];
            int length = 0;
            while (true) {
                if (length == buffer.length) {
                    if (length > Main.MAX_IMAGE_BYTES) {
                        return -1;
                    }
                    byte[] bigger = new byte[Math.min(buffer.length * 2, Main.MAX_IMAGE_BYTES + 1)];
                    System.arraycopy(buffer, 0, bigger, 0, length);
                    buffer = bigger;
                }
                int n = in.read(buffer, length, buffer.length - length);
                if (n < 0) {
                    break;
                }
                length += n;
            }
            if (length > Main.MAX_IMAGE_BYTES) {
                return -1;
            }
            holder[0] = buffer;
            return length;
        } finally {
            in.close();
        }
    }

    /** Computer → phone. Returns a message for the log; throws on failure. */
    static String setImage(String mime, byte[] data, int offset, int length) throws IOException {
        String type = mime.toLowerCase(Locale.ROOT);
        String extension = extensionFor(type);
        if (extension == null) {
            throw new IllegalArgumentException("unsupported image type " + mime);
        }
        if (length <= 0 || length > Main.MAX_IMAGE_BYTES) {
            throw new IllegalArgumentException("image size " + length + " is out of range");
        }
        ContentResolver resolver = FakeContext.get().getContentResolver();
        Uri uri = Uri.parse("content://" + AUTHORITY + "/clip." + extension);
        OutputStream os = resolver.openOutputStream(uri, "wt");
        if (os == null) {
            throw new FileNotFoundException("the companion APK's provider gave no stream");
        }
        try {
            os.write(data, offset, length);
        } finally {
            os.close();
        }
        Bundle answer = resolver.call(AUTHORITY, "setClip", type, null);
        if (answer == null || !answer.getBoolean("ok")) {
            throw new IOException("setClip: " + (answer == null ? "no answer" : answer.getString("message")));
        }
        return "clipboard image set: " + type + ", " + length + " bytes";
    }

    /** Image types the companion APK serves (its ClipProvider has the same table). */
    static String extensionFor(String mime) {
        switch (mime) {
            case "image/png":
                return "png";
            case "image/jpeg":
            case "image/jpg":
                return "jpg";
            case "image/gif":
                return "gif";
            case "image/webp":
                return "webp";
            case "image/bmp":
                return "bmp";
            case "image/heic":
                return "heic";
            case "image/heif":
                return "heif";
            case "image/tiff":
                return "tiff";
            case "image/avif":
                return "avif";
            default:
                return null;
        }
    }
}
