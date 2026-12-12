package phonestra.spike;

import android.app.Activity;
import android.graphics.Color;
import android.os.Bundle;
import android.text.Editable;
import android.text.TextWatcher;
import android.util.Log;
import android.view.Gravity;
import android.view.MotionEvent;
import android.view.View;
import android.view.WindowManager;
import android.widget.EditText;

/**
 * Phase 2 typing test: one focused EditText filling the window. Every text change is logged as
 * "PhonestraType: <text>", so typed characters can be checked without screenshots:
 *
 *   adb logcat -c; adb logcat -s PhonestraType
 *
 * Pointer events on the field are logged under a second tag, "PhonestraTouch" (action, source,
 * tool type, raw display coordinates, buttons), to check mouse injection:
 *
 *   adb logcat -s PhonestraTouch
 */
public final class TypeTestActivity extends Activity {

    private static final String TAG = "PhonestraType";
    private static final String TOUCH_TAG = "PhonestraTouch";

    private static void logMotion(MotionEvent e) {
        Log.i(TOUCH_TAG, MotionEvent.actionToString(e.getActionMasked())
                + " source=0x" + Integer.toHexString(e.getSource())
                + " tool=" + e.getToolType(0)
                + " raw=" + Math.round(e.getRawX()) + "," + Math.round(e.getRawY())
                + " buttons=" + e.getButtonState()
                + " vscroll=" + e.getAxisValue(MotionEvent.AXIS_VSCROLL));
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        EditText edit = new EditText(this);
        edit.setGravity(Gravity.TOP | Gravity.START);
        edit.setTextColor(Color.WHITE);
        edit.setBackgroundColor(Color.BLACK);
        edit.setTextSize(28f);
        // Plain text: no autocorrect or suggestions rewriting what the keyboard typed.
        edit.setInputType(android.text.InputType.TYPE_CLASS_TEXT
                | android.text.InputType.TYPE_TEXT_FLAG_MULTI_LINE
                | android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        edit.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {
            }

            @Override
            public void onTextChanged(CharSequence s, int start, int before, int count) {
            }

            @Override
            public void afterTextChanged(Editable s) {
                Log.i(TAG, s.toString());
            }
        });
        // Anonymous classes, not lambdas: build.sh compiles with -source 8 against android.jar.
        edit.setOnTouchListener(new View.OnTouchListener() {
            @Override
            public boolean onTouch(View v, MotionEvent e) {
                logMotion(e);
                return false;
            }
        });
        edit.setOnGenericMotionListener(new View.OnGenericMotionListener() {
            @Override
            public boolean onGenericMotion(View v, MotionEvent e) {
                if (e.getActionMasked() != MotionEvent.ACTION_HOVER_MOVE) {
                    logMotion(e); // hover moves are too many; enter/exit/scroll are enough
                }
                return false;
            }
        });
        setContentView(edit);
        edit.requestFocus();
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_HIDDEN);
        Log.i(TAG, "");
    }
}
