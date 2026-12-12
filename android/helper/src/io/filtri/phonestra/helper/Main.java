package io.filtri.phonestra.helper;

import android.net.LocalServerSocket;
import android.net.LocalSocket;
import android.os.Looper;

import java.io.BufferedInputStream;
import java.io.BufferedOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.EOFException;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/**
 * Phonestra's phone helper (Phase 3, D-021). Runs as the shell user, next to scrcpy-server:
 *
 *   CLASSPATH=/data/local/tmp/phonestra/helper.jar app_process / io.filtri.phonestra.helper.Main <version> <socket name> [--no-clipboard]
 *
 * It listens on localabstract:<socket name>, accepts one connection from the computer (through
 * `adb forward`), and speaks PROTOCOL.md §8: it sends the phone's clipboard images, puts the
 * computer's images on the phone's clipboard through the companion APK's provider, sets the
 * keyboard layout of "Phonestra Keyboard", and (Phase 4) answers app labels and icons. With
 * --no-clipboard it doesn't watch the clipboard. It exits when the connection closes. Every output
 * line starts with "[helper] ".
 */
public final class Main {

    /** The helper's version: the core passes the one it expects (resources::HELPER_VERSION). */
    public static final String VERSION = "2";
    /** PROTOCOL.md §8 (the core's helper::PROTOCOL_VERSION). 2: APP_INFO, --no-clipboard. */
    public static final int PROTOCOL_VERSION = 2;

    // Frame types (PROTOCOL.md §8).
    static final int HELLO = 1;
    static final int CLIP_IMAGE = 2;
    static final int SET_CLIP_IMAGE = 3;
    static final int SET_KEYBOARD_LAYOUT = 4;
    static final int RESULT = 5;
    static final int APP_INFO = 6;
    static final int APP_INFO_REPLY = 7;

    /** Images larger than this are not sent or accepted (D-021). */
    static final int MAX_IMAGE_BYTES = 20 * 1024 * 1024;
    /** An image plus its mime header. */
    private static final int MAX_FRAME = MAX_IMAGE_BYTES + 1 + 255;
    /** Exit if the computer hasn't connected by then (it kills us anyway; this covers a lost adb). */
    private static final long ACCEPT_TIMEOUT_MS = 15000;

    private static final Object OUT_LOCK = new Object();
    private static DataOutputStream out;
    private static volatile boolean connected;
    /** SET_KEYBOARD_LAYOUT waits for the keyboard to appear: one at a time, off the reader thread. */
    private static final ExecutorService KEYBOARD = Executors.newSingleThreadExecutor();
    /** APP_INFO loads icons (tens to hundreds of ms): one at a time, off the reader thread. */
    private static final ExecutorService APPS = Executors.newSingleThreadExecutor();
    private static final String NO_CLIPBOARD = "--no-clipboard";

    private Main() {
    }

    public static void main(String[] args) {
        if (args.length < 2 || args.length > 3 || (args.length == 3 && !NO_CLIPBOARD.equals(args[2]))) {
            log("ERROR: usage: app_process / io.filtri.phonestra.helper.Main <version> <socket name> [" + NO_CLIPBOARD + "]");
            System.exit(2);
        }
        if (!VERSION.equals(args[0])) {
            log("ERROR: version mismatch: the computer expects " + args[0] + ", this helper is " + VERSION);
            System.exit(1);
        }
        Thread.setDefaultUncaughtExceptionHandler(new Thread.UncaughtExceptionHandler() {
            @Override
            public void uncaughtException(Thread t, Throwable e) {
                log("ERROR: uncaught in " + t.getName() + ": " + e);
                System.exit(1);
            }
        });
        try {
            run(args[1], args.length < 3);
        } catch (Throwable e) {
            log("ERROR: " + e);
            System.exit(1);
        }
    }

    @SuppressWarnings("deprecation") // Looper.prepareMainLooper: still how an app_process main gets a main Looper
    private static void run(String socketName, boolean clipboard) throws Exception {
        // ActivityThread (Workarounds) needs a Looper; the clipboard listener runs on this one.
        Looper.prepareMainLooper();
        Workarounds.apply();

        LocalServerSocket server = new LocalServerSocket(socketName);
        log("listening on localabstract:" + socketName);
        Thread watchdog = new Thread(new Runnable() {
            @Override
            public void run() {
                try {
                    Thread.sleep(ACCEPT_TIMEOUT_MS);
                } catch (InterruptedException e) {
                    return;
                }
                if (!connected) {
                    log("ERROR: nobody connected within " + ACCEPT_TIMEOUT_MS / 1000 + " s; exiting");
                    System.exit(1);
                }
            }
        }, "phonestra-helper-watchdog");
        watchdog.setDaemon(true);
        watchdog.start();

        final LocalSocket socket = server.accept();
        connected = true;
        server.close(); // one connection only
        out = new DataOutputStream(new BufferedOutputStream(socket.getOutputStream(), 1 << 16));

        byte[] version = VERSION.getBytes(StandardCharsets.UTF_8);
        byte[] hello = new byte[4 + version.length];
        putInt(hello, 0, PROTOCOL_VERSION);
        System.arraycopy(version, 0, hello, 4, version.length);
        send(HELLO, hello);
        log("connected (helper " + VERSION + ", protocol " + PROTOCOL_VERSION + ")");

        if (clipboard) {
            Clipboard.start();
        } else {
            log("not watching the clipboard (" + NO_CLIPBOARD + ")");
        }

        Thread reader = new Thread(new Runnable() {
            @Override
            public void run() {
                try {
                    readLoop(new DataInputStream(new BufferedInputStream(socket.getInputStream(), 1 << 16)));
                } catch (EOFException e) {
                    // closed mid-frame
                } catch (IOException e) {
                    log("connection: " + e.getMessage());
                }
                log("the computer closed the connection; exiting");
                System.exit(0);
            }
        }, "phonestra-helper-reader");
        reader.start();

        Looper.loop();
    }

    private static void readLoop(DataInputStream in) throws IOException {
        while (true) {
            int type = in.read();
            if (type < 0) {
                return;
            }
            int length = in.readInt();
            if (length < 0 || length > MAX_FRAME) {
                log("ERROR: frame of type " + type + " has a bad length (" + length + ")");
                return;
            }
            switch (type) {
                case SET_CLIP_IMAGE: {
                    byte[] payload = new byte[length];
                    in.readFully(payload);
                    onSetClipImage(payload);
                    break;
                }
                case SET_KEYBOARD_LAYOUT: {
                    byte[] payload = new byte[length];
                    in.readFully(payload);
                    onSetKeyboardLayout(payload);
                    break;
                }
                case APP_INFO: {
                    byte[] payload = new byte[length];
                    in.readFully(payload);
                    onAppInfo(payload);
                    break;
                }
                default: {
                    // Unknown types are skipped (PROTOCOL.md §8).
                    int left = length;
                    while (left > 0) {
                        int n = in.skipBytes(left);
                        if (n <= 0) {
                            throw new EOFException();
                        }
                        left -= n;
                    }
                    log("skipped a frame of unknown type " + type);
                }
            }
        }
    }

    /** SET_CLIP_IMAGE: u8 mime length, mime, image bytes. Answered with RESULT. */
    private static void onSetClipImage(byte[] payload) {
        try {
            if (payload.length < 1) {
                throw new IllegalArgumentException("empty SET_CLIP_IMAGE");
            }
            int mimeLength = payload[0] & 0xff;
            int offset = 1 + mimeLength;
            if (offset > payload.length) {
                throw new IllegalArgumentException("SET_CLIP_IMAGE mime is cut off");
            }
            String mime = new String(payload, 1, mimeLength, StandardCharsets.UTF_8);
            String message = Clipboard.setImage(mime, payload, offset, payload.length - offset);
            log(message);
            result(SET_CLIP_IMAGE, true, message);
        } catch (Throwable e) {
            log("ERROR: could not set the clipboard image: " + e);
            result(SET_CLIP_IMAGE, false, String.valueOf(e));
        }
    }

    /** SET_KEYBOARD_LAYOUT: u8 name length, device name, UTF-8 layout descriptor. */
    private static void onSetKeyboardLayout(byte[] payload) {
        if (payload.length < 1 || 1 + (payload[0] & 0xff) > payload.length) {
            result(SET_KEYBOARD_LAYOUT, false, "malformed SET_KEYBOARD_LAYOUT");
            return;
        }
        int nameLength = payload[0] & 0xff;
        final String name = new String(payload, 1, nameLength, StandardCharsets.UTF_8);
        final String descriptor = new String(payload, 1 + nameLength, payload.length - 1 - nameLength, StandardCharsets.UTF_8);
        KEYBOARD.execute(new Runnable() {
            @Override
            public void run() {
                try {
                    String message = KeyboardLayout.set(name, descriptor);
                    log(message);
                    result(SET_KEYBOARD_LAYOUT, true, message);
                } catch (Throwable e) {
                    Throwable cause = e.getCause() != null ? e.getCause() : e;
                    log("ERROR: could not set the keyboard layout: " + cause);
                    result(SET_KEYBOARD_LAYOUT, false, String.valueOf(cause));
                }
            }
        });
    }

    /** APP_INFO: answered with APP_INFO_REPLY, or RESULT(APP_INFO, false) if the request is bad. */
    private static void onAppInfo(final byte[] payload) {
        APPS.execute(new Runnable() {
            @Override
            public void run() {
                long start = System.nanoTime();
                try {
                    byte[] reply = AppInfo.reply(payload);
                    send(APP_INFO_REPLY, reply);
                    debug("APP_INFO answered in " + (System.nanoTime() - start) / 1000000 + " ms (" + reply.length + " bytes)");
                } catch (Throwable e) {
                    log("ERROR: APP_INFO: " + e);
                    result(APP_INFO, false, String.valueOf(e));
                }
            }
        });
    }

    // ---- output ------------------------------------------------------------------------------

    /** CLIP_IMAGE: u8 mime length, mime, data[0..length). */
    static void sendClipImage(String mime, byte[] data, int length) {
        byte[] m = mime.getBytes(StandardCharsets.UTF_8);
        if (m.length > 255) {
            return;
        }
        byte[] header = new byte[1 + m.length];
        header[0] = (byte) m.length;
        System.arraycopy(m, 0, header, 1, m.length);
        send(CLIP_IMAGE, header, data, length);
    }

    /** RESULT: u8 request type, u8 ok, UTF-8 message. */
    static void result(int request, boolean ok, String message) {
        byte[] text = (message == null ? "" : message).getBytes(StandardCharsets.UTF_8);
        byte[] payload = new byte[2 + text.length];
        payload[0] = (byte) request;
        payload[1] = (byte) (ok ? 1 : 0);
        System.arraycopy(text, 0, payload, 2, text.length);
        send(RESULT, payload);
    }

    private static void send(int type, byte[] payload) {
        send(type, payload, null, 0);
    }

    /** One frame: u8 type, u32 length, head, then tail[0..tailLength). */
    private static void send(int type, byte[] head, byte[] tail, int tailLength) {
        synchronized (OUT_LOCK) {
            try {
                out.writeByte(type);
                out.writeInt(head.length + tailLength);
                out.write(head);
                if (tail != null) {
                    out.write(tail, 0, tailLength);
                }
                out.flush();
            } catch (IOException e) {
                log("the computer closed the connection (" + e.getMessage() + "); exiting");
                System.exit(0);
            }
        }
    }

    private static void putInt(byte[] b, int at, int v) {
        b[at] = (byte) (v >>> 24);
        b[at + 1] = (byte) (v >>> 16);
        b[at + 2] = (byte) (v >>> 8);
        b[at + 3] = (byte) v;
    }

    // ---- log (stdout, read by the core) -------------------------------------------------------

    static void log(String message) {
        System.out.println("[helper] " + message);
        System.out.flush();
    }

    static void debug(String message) {
        log("debug: " + message);
    }
}
