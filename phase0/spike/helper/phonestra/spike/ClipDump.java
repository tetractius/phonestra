package phonestra.spike;

import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ClipboardManager;
import android.content.Context;
import android.net.Uri;
import android.os.Looper;
import android.os.PersistableBundle;

/**
 * Phase 0 spike, NOT product code. Runs as the shell user via app_process, with the
 * unmodified scrcpy-server jar on the CLASSPATH so we can reuse its FakeContext
 * (a Context that impersonates com.android.shell; see scrcpy FakeContext.java).
 *
 *   CLASSPATH=/data/local/tmp/phonestra/scrcpy-server.jar:/data/local/tmp/phonestra/clipdump.jar \
 *     app_process / phonestra.spike.ClipDump dump|watch|set-uri <uri> <mime>
 *
 * Output is line-based for the driving script: lines starting with "URI " carry
 * content URIs to fetch with `content read --uri`.
 */
public final class ClipDump {

    public static void main(String[] args) throws Exception {
        Looper.prepareMainLooper();
        Class.forName("com.genymobile.scrcpy.Workarounds").getMethod("apply").invoke(null);
        Context ctx = (Context) Class.forName("com.genymobile.scrcpy.FakeContext").getMethod("get").invoke(null);
        final ClipboardManager cm = (ClipboardManager) ctx.getSystemService(Context.CLIPBOARD_SERVICE);
        if (cm == null) {
            System.out.println("ERROR no clipboard manager");
            return;
        }
        System.out.println("MANAGER " + cm.getClass().getName());

        String mode = args.length > 0 ? args[0] : "dump";
        switch (mode) {
            case "dump":
                dump(cm);
                break;
            case "watch":
                cm.addPrimaryClipChangedListener(new ClipboardManager.OnPrimaryClipChangedListener() {
                    @Override
                    public void onPrimaryClipChanged() {
                        dump(cm);
                    }
                });
                System.out.println("WATCHING");
                System.out.flush();
                Looper.loop();
                break;
            case "set-uri": {
                ClipDescription desc = new ClipDescription("phonestra-spike", new String[] {args[2]});
                cm.setPrimaryClip(new ClipData(desc, new ClipData.Item(Uri.parse(args[1]))));
                System.out.println("SET " + args[1]);
                break;
            }
            default:
                System.out.println("ERROR unknown mode " + mode);
        }
    }

    private static void dump(ClipboardManager cm) {
        try {
            long t = System.currentTimeMillis();
            ClipData clip = cm.getPrimaryClip();
            if (clip == null) {
                System.out.println("CLIP t=" + t + " null (no clip, or access denied)");
                System.out.flush();
                return;
            }
            ClipDescription d = clip.getDescription();
            StringBuilder mimes = new StringBuilder();
            for (int i = 0; i < d.getMimeTypeCount(); i++) {
                mimes.append(i == 0 ? "" : ",").append(d.getMimeType(i));
            }
            PersistableBundle extras = d.getExtras();
            System.out.println("CLIP t=" + t + " label=" + d.getLabel() + " mimes=[" + mimes + "] items=" + clip.getItemCount()
                    + " ts=" + d.getTimestamp() + " extras=" + (extras == null ? "null" : extras.keySet()));
            for (int i = 0; i < clip.getItemCount(); i++) {
                ClipData.Item it = clip.getItemAt(i);
                CharSequence text = it.getText();
                String html = it.getHtmlText();
                System.out.println("ITEM " + i
                        + " text=" + (text == null ? "null" : "len" + text.length() + ":" + abbreviate(text))
                        + " html=" + (html == null ? "null" : "len" + html.length())
                        + " intent=" + it.getIntent()
                        + " uri=" + it.getUri());
                if (it.getUri() != null) {
                    System.out.println("URI " + it.getUri());
                }
            }
        } catch (Throwable e) {
            System.out.println("ERROR " + e);
        }
        System.out.flush();
    }

    private static String abbreviate(CharSequence s) {
        String one = s.toString().replace('\n', ' ');
        return one.length() > 60 ? one.substring(0, 60) + "..." : one;
    }
}
