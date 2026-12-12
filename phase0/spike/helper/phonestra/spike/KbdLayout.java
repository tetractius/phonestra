package phonestra.spike;

import android.os.IBinder;

import java.lang.reflect.Method;
import java.lang.reflect.Modifier;
import java.util.Arrays;

/**
 * Phase 2 spike, NOT product code: can a shell-uid process read or set the keyboard layout of
 * an input device (the UHID "Phonestra Keyboard")? Shell holds SET_KEYBOARD_LAYOUT.
 *
 *   CLASSPATH=/data/local/tmp/phonestra/clipdump.jar app_process / phonestra.spike.KbdLayout methods
 *   … KbdLayout devices                      input devices: id, name, descriptor
 *   … KbdLayout layouts [filter]             keyboard layouts the system offers
 *   … KbdLayout override <device name> <layout descriptor>
 *         IInputManager.setKeyboardLayoutOverrideForInputDevice for that device (it must exist,
 *         i.e. during a session). Persisted in the input manager's data store under
 *         GLOBAL_OVERRIDE_KEY for the device descriptor, whatever the IME. A null descriptor is
 *         rejected ("keyboardLayoutDescriptor must not be null"), so it can't be cleared this way.
 */
public final class KbdLayout {

    private static Object inputManager() throws Exception {
        IBinder b = (IBinder) Class.forName("android.os.ServiceManager").getMethod("getService", String.class).invoke(null, "input");
        return Class.forName("android.hardware.input.IInputManager$Stub").getMethod("asInterface", IBinder.class).invoke(null, b);
    }

    public static void main(String[] args) throws Exception {
        String mode = args.length > 0 ? args[0] : "methods";
        Object im = inputManager();
        switch (mode) {
            case "methods":
                for (Method m : im.getClass().getMethods()) {
                    if (m.getName().contains("Layout") || m.getName().contains("Keyboard")) {
                        System.out.println(m.getReturnType().getSimpleName() + " " + m.getName() + Arrays.toString(m.getParameterTypes()));
                    }
                }
                break;
            case "devices": {
                int[] ids = (int[]) im.getClass().getMethod("getInputDeviceIds").invoke(im);
                for (int id : ids) {
                    Object dev = im.getClass().getMethod("getInputDevice", int.class).invoke(im, id);
                    if (dev == null) {
                        continue;
                    }
                    String name = (String) dev.getClass().getMethod("getName").invoke(dev);
                    String desc = (String) dev.getClass().getMethod("getDescriptor").invoke(dev);
                    Object ident = dev.getClass().getMethod("getIdentifier").invoke(dev);
                    System.out.println("DEVICE " + id + " name=" + name + " descriptor=" + desc + " identifier=" + ident);
                }
                break;
            }
            case "layouts": {
                String filter = args.length > 1 ? args[1].toLowerCase() : "";
                Object[] layouts = (Object[]) im.getClass().getMethod("getKeyboardLayouts").invoke(im);
                for (Object l : layouts) {
                    String d = (String) l.getClass().getMethod("getDescriptor").invoke(l);
                    String label = (String) l.getClass().getMethod("getLabel").invoke(l);
                    if (d.toLowerCase().contains(filter) || label.toLowerCase().contains(filter)) {
                        System.out.println("LAYOUT " + d + " label=" + label);
                    }
                }
                break;
            }
            case "override": {
                String wanted = args[1];
                String layout = "null".equals(args[2]) ? null : args[2];
                int[] ids = (int[]) im.getClass().getMethod("getInputDeviceIds").invoke(im);
                boolean found = false;
                for (int id : ids) {
                    Object dev = im.getClass().getMethod("getInputDevice", int.class).invoke(im, id);
                    if (dev == null || !wanted.equals(dev.getClass().getMethod("getName").invoke(dev))) {
                        continue;
                    }
                    found = true;
                    Object ident = dev.getClass().getMethod("getIdentifier").invoke(dev);
                    Class<?> identClass = Class.forName("android.hardware.input.InputDeviceIdentifier");
                    im.getClass().getMethod("setKeyboardLayoutOverrideForInputDevice", identClass, String.class).invoke(im, ident, layout);
                    System.out.println("OK override " + id + " " + ident + " -> " + layout);
                }
                if (!found) {
                    System.out.println("ERROR no input device named " + wanted);
                }
                break;
            }
            default:
                System.out.println("ERROR unknown mode " + mode);
        }
    }
}
