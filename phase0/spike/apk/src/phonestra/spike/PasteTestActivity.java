package phonestra.spike;

import android.app.Activity;
import android.content.ClipData;
import android.content.ClipDescription;
import android.content.ClipboardManager;
import android.graphics.Color;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.util.Log;
import android.view.ContentInfo;
import android.view.Gravity;
import android.view.OnReceiveContentListener;
import android.view.View;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.io.InputStream;
import java.security.MessageDigest;

/**
 * Phase 3 paste test: proves that *another app* (this one, a different uid) can read an image the
 * computer put on the phone's clipboard (the companion APK's provider URI, through the clipboard's
 * grant). Every image pasted or read is logged as
 *
 *   PhonestraPaste: <mime> <size> <sha256>
 *
 *   adb logcat -c; adb logcat -s PhonestraPaste
 *
 * Two ways in: Ctrl+V into the focused field (Android 12+ OnReceiveContentListener for image/*),
 * or the "Paste" button, which reads ClipboardManager.getPrimaryClip() itself.
 */
public final class PasteTestActivity extends Activity {

    private static final String TAG = "PhonestraPaste";
    private TextView status;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.BLACK);

        Button paste = new Button(this);
        paste.setText("Paste");
        paste.setOnClickListener(new View.OnClickListener() {
            @Override
            public void onClick(View v) {
                ClipboardManager cm = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
                ClipData clip = cm.getPrimaryClip();
                if (clip == null) {
                    show("button: no clip");
                    return;
                }
                handle("button", clip);
            }
        });
        root.addView(paste);

        status = new TextView(this);
        status.setTextColor(Color.WHITE);
        status.setTextSize(20f);
        status.setText("Ctrl+V an image into the field below, or press Paste");
        root.addView(status);

        EditText edit = new EditText(this);
        edit.setGravity(Gravity.TOP | Gravity.START);
        edit.setTextColor(Color.WHITE);
        edit.setBackgroundColor(Color.DKGRAY);
        edit.setHint("paste here");
        if (Build.VERSION.SDK_INT >= 31) {
            edit.setOnReceiveContentListener(new String[] {"image/*"}, new OnReceiveContentListener() {
                @Override
                public ContentInfo onReceiveContent(View view, ContentInfo payload) {
                    // Only called for image/* content (the mime filter above); text pastes go
                    // into the field as usual. Consumed: nothing is inserted.
                    handle("paste", payload.getClip());
                    return null;
                }
            });
        }
        root.addView(edit, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));
        setContentView(root);
        edit.requestFocus();
    }

    private void handle(final String how, final ClipData clip) {
        final ClipDescription description = clip.getDescription();
        new Thread(new Runnable() {
            @Override
            public void run() {
                for (int i = 0; i < clip.getItemCount(); i++) {
                    Uri uri = clip.getItemAt(i).getUri();
                    if (uri == null) {
                        show(how + ": item " + i + " has no URI (mimes " + description + ")");
                        continue;
                    }
                    try {
                        String mime = getContentResolver().getType(uri);
                        MessageDigest sha = MessageDigest.getInstance("SHA-256");
                        long size = 0;
                        InputStream in = getContentResolver().openInputStream(uri);
                        try {
                            byte[] buf = new byte[64 * 1024];
                            int n;
                            while ((n = in.read(buf)) > 0) {
                                sha.update(buf, 0, n);
                                size += n;
                            }
                        } finally {
                            in.close();
                        }
                        StringBuilder hex = new StringBuilder();
                        for (byte b : sha.digest()) {
                            hex.append(String.format("%02x", b));
                        }
                        String line = mime + " " + size + " " + hex;
                        Log.i(TAG, line);
                        show(how + ": " + line);
                    } catch (Throwable e) {
                        Log.w(TAG, "error " + how + " " + e);
                        show(how + ": error " + e);
                    }
                }
            }
        }).start();
    }

    private void show(final String text) {
        runOnUiThread(new Runnable() {
            @Override
            public void run() {
                status.setText(text);
            }
        });
    }
}
