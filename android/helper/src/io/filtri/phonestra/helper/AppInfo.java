package io.filtri.phonestra.helper;

import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.io.PrintStream;
import java.nio.charset.StandardCharsets;

/**
 * App labels and icons for the computer's app switcher (Phase 4, D-022; PROTOCOL.md §8 APP_INFO).
 * PackageManager is used as the shell user through {@link FakeContext}, like scrcpy's app list.
 * Icons are drawn into a square ARGB bitmap of the requested size, so adaptive icons come out
 * in the launcher's shape on a transparent background, and compressed to PNG. A package that
 * isn't installed (or fails) gets an empty label and an empty icon: the reply never fails as a
 * whole for one app.
 *
 * One UI's "live icons" (Clock, Calendar) run the app's own loader in this process. Clock's reads
 * a setting as the system package, which the shell user may not do; it prints a stack trace and
 * One UI falls back to the static icon (measured). System.err is muted meanwhile, so that noise
 * doesn't reach the computer's log; the helper's own messages go to System.out.
 */
final class AppInfo {

    /** Icon sizes the computer may ask for, in pixels. */
    private static final int MIN_ICON_PX = 16;
    private static final int MAX_ICON_PX = 512;
    /** Labels are cut to this many characters (the reply's label length is a u16). */
    private static final int MAX_LABEL_CHARS = 256;
    private static final PrintStream DISCARD = new PrintStream(new OutputStream() {
        @Override
        public void write(int b) {
        }

        @Override
        public void write(byte[] b, int off, int len) {
        }
    });

    private AppInfo() {
    }

    /**
     * Request: u16 icon size, u16 count, count × (u8 length, package).
     * Reply: u16 count, count × (u8 package length, package, u16 label length, label, u32 PNG
     * length, PNG), in the request's order.
     */
    static byte[] reply(byte[] request) throws IOException {
        PrintStream err = System.err;
        System.setErr(DISCARD);
        try {
            return build(request);
        } finally {
            System.setErr(err);
        }
    }

    private static byte[] build(byte[] request) throws IOException {
        DataInputStream in = new DataInputStream(new ByteArrayInputStream(request));
        int size = in.readUnsignedShort();
        if (size < MIN_ICON_PX || size > MAX_ICON_PX) {
            throw new IllegalArgumentException("icon size " + size + " px is out of range");
        }
        int count = in.readUnsignedShort();
        PackageManager pm = FakeContext.get().getPackageManager();
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        DataOutputStream out = new DataOutputStream(bytes);
        out.writeShort(count);
        for (int i = 0; i < count; i++) {
            byte[] name = new byte[in.readUnsignedByte()];
            in.readFully(name);
            String packageName = new String(name, StandardCharsets.UTF_8);
            String label = "";
            byte[] png = new byte[0];
            try {
                ApplicationInfo info = pm.getApplicationInfo(packageName, 0);
                CharSequence l = info.loadLabel(pm);
                label = l == null ? "" : l.toString();
                if (label.length() > MAX_LABEL_CHARS) {
                    label = label.substring(0, MAX_LABEL_CHARS);
                }
                png = iconPng(info.loadIcon(pm), size);
            } catch (PackageManager.NameNotFoundException e) {
                Main.debug("APP_INFO: " + packageName + " is not installed for user 0");
            } catch (Throwable e) {
                Main.log("WARN: APP_INFO: " + packageName + ": " + e);
            }
            byte[] labelBytes = label.getBytes(StandardCharsets.UTF_8);
            out.writeByte(name.length);
            out.write(name);
            out.writeShort(labelBytes.length);
            out.write(labelBytes);
            out.writeInt(png.length);
            out.write(png);
        }
        out.flush();
        return bytes.toByteArray();
    }

    private static byte[] iconPng(Drawable icon, int size) {
        if (icon == null) {
            return new byte[0];
        }
        Bitmap bitmap = Bitmap.createBitmap(size, size, Bitmap.Config.ARGB_8888);
        try {
            Canvas canvas = new Canvas(bitmap);
            icon.setBounds(0, 0, size, size);
            icon.draw(canvas);
            ByteArrayOutputStream png = new ByteArrayOutputStream();
            bitmap.compress(Bitmap.CompressFormat.PNG, 100, png);
            return png.toByteArray();
        } finally {
            bitmap.recycle();
        }
    }
}
