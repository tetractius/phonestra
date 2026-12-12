package io.filtri.phonestra.helper;

import android.os.IBinder;
import android.os.SystemClock;
import android.view.InputDevice;

import java.lang.reflect.Method;

/**
 * Sets the physical-keyboard layout of an input device by name, as Settings › Physical keyboard
 * would (D-020, found in Phase 2 with phase0/spike/helper/…/KbdLayout.java): the shell user holds
 * SET_KEYBOARD_LAYOUT, and IInputManager.setKeyboardLayoutOverrideForInputDevice applies at once.
 * Android remembers it per device across sessions; it can be changed but not cleared.
 */
final class KeyboardLayout {

    /** The UHID keyboard appears a moment after the computer creates it: wait this long. */
    private static final long WAIT_MS = 3000;

    private KeyboardLayout() {
    }

    static String set(String deviceName, String descriptor) throws Exception {
        IBinder binder = (IBinder) Class.forName("android.os.ServiceManager").getMethod("getService", String.class).invoke(null, "input");
        Object im = Class.forName("android.hardware.input.IInputManager$Stub").getMethod("asInterface", IBinder.class).invoke(null, binder);
        Class<?> identifierClass = Class.forName("android.hardware.input.InputDeviceIdentifier");
        Method override = im.getClass().getMethod("setKeyboardLayoutOverrideForInputDevice", identifierClass, String.class);
        Method deviceIds = im.getClass().getMethod("getInputDeviceIds");
        Method device = im.getClass().getMethod("getInputDevice", int.class);
        Method getIdentifier = InputDevice.class.getMethod("getIdentifier");

        // An unknown descriptor would be stored as is and silently ignored: check it first.
        Object layout = im.getClass().getMethod("getKeyboardLayout", String.class).invoke(im, descriptor);
        if (layout == null) {
            throw new IllegalArgumentException("the phone has no keyboard layout " + descriptor);
        }

        long deadline = SystemClock.uptimeMillis() + WAIT_MS;
        while (true) {
            int count = 0;
            for (int id : (int[]) deviceIds.invoke(im)) {
                InputDevice dev = (InputDevice) device.invoke(im, id);
                if (dev == null || !deviceName.equals(dev.getName())) {
                    continue;
                }
                override.invoke(im, getIdentifier.invoke(dev), descriptor);
                count++;
            }
            if (count > 0) {
                return "keyboard layout of \"" + deviceName + "\" set to " + descriptor + (count > 1 ? " (" + count + " devices)" : "");
            }
            if (SystemClock.uptimeMillis() >= deadline) {
                throw new IllegalStateException("no input device named \"" + deviceName + "\" after " + WAIT_MS / 1000 + " s");
            }
            Thread.sleep(100);
        }
    }
}
