package phonestra.spike;

import android.app.Activity;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.os.Bundle;
import android.os.SystemClock;
import android.view.Display;
import android.view.View;

/**
 * Phase 0 spike: redraws every vsync so the virtual display always has new content.
 * Shows a frame counter, the display refresh rate and a bar sweeping once per second,
 * which also makes motion-to-photon latency visible against a stopwatch later.
 */
public final class AnimActivity extends Activity {

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        setContentView(new AnimView(this));
    }

    private static final class AnimView extends View {
        private final Paint bar = new Paint();
        private final Paint text = new Paint(Paint.ANTI_ALIAS_FLAG);
        private long frames;
        private long fpsWindowStart = SystemClock.uptimeMillis();
        private long fpsWindowFrames;
        private float fps;

        AnimView(Context ctx) {
            super(ctx);
            bar.setColor(Color.WHITE);
            text.setColor(Color.GREEN);
            text.setTextSize(48f * getResources().getDisplayMetrics().density);
        }

        @Override
        protected void onDraw(Canvas c) {
            c.drawColor(Color.BLACK);
            long now = SystemClock.uptimeMillis();
            frames++;
            fpsWindowFrames++;
            if (now - fpsWindowStart >= 1000) {
                fps = fpsWindowFrames * 1000f / (now - fpsWindowStart);
                fpsWindowStart = now;
                fpsWindowFrames = 0;
            }
            int w = getWidth();
            float x = (now % 1000) / 1000f * w;
            c.drawRect(x, 0, x + w / 50f, getHeight(), bar);
            Display d = getDisplay();
            String hz = d == null ? "?" : String.format("%.1f", d.getRefreshRate());
            float line = text.getTextSize() * 1.2f;
            c.drawText("frame " + frames, 40, line, text);
            c.drawText(String.format("app fps %.1f  display %s Hz  id %s", fps, hz, d == null ? "?" : d.getDisplayId()), 40, 2 * line, text);
            c.drawText("t=" + (now % 100000) + " ms", 40, 3 * line, text);
            postInvalidateOnAnimation();
        }
    }
}
