package io.filtri.phonestra.tone;

import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioTimestamp;
import android.media.AudioTrack;

/**
 * Test tool for Phonestra's sound (Phase 4d), not part of the app: plays generated beeps on the
 * phone so a session has something to capture. Run as the shell user:
 *
 *   adb shell CLASSPATH=/data/local/tmp/phonestra-tone.jar app_process / io.filtri.phonestra.tone.Tone [seconds] [hz]
 *
 * Every second: a 200 ms sine burst at {@code hz} (default 880) at -20 dBFS, then silence.
 * Prints one line per burst with the phone's CLOCK_MONOTONIC time (µs) at which its first sample
 * plays, from AudioTrack's timestamp: the same clock as scrcpy's audio and video pts.
 */
public final class Tone {
    private static final int RATE = 48000;

    public static void main(String[] args) throws Exception {
        double seconds = args.length > 0 ? Double.parseDouble(args[0]) : 10;
        double hz = args.length > 1 ? Double.parseDouble(args[1]) : 880;
        int frames = RATE; // one second per cycle
        int burst = RATE / 5; // 200 ms
        short[] cycle = new short[frames * 2];
        double amp = 0.1 * Short.MAX_VALUE; // -20 dBFS
        for (int i = 0; i < burst; i++) {
            // 2 ms fade in/out, so the onset is sharp but click-free.
            double env = Math.min(1, Math.min(i, burst - 1 - i) / (RATE * 0.002));
            short v = (short) (amp * env * Math.sin(2 * Math.PI * hz * i / RATE));
            cycle[2 * i] = v;
            cycle[2 * i + 1] = v;
        }
        AudioTrack track = new AudioTrack.Builder()
                .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                        .build())
                .setAudioFormat(new AudioFormat.Builder()
                        .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                        .setSampleRate(RATE)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                        .build())
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setBufferSizeInBytes(RATE / 10 * 4)
                .build();
        track.play();
        int cycles = (int) Math.ceil(seconds);
        long written = 0;
        AudioTimestamp ts = new AudioTimestamp();
        for (int c = 0; c < cycles; c++) {
            long burstFrame = written;
            track.write(cycle, 0, cycle.length);
            written += frames;
            // Map the burst's first frame to CLOCK_MONOTONIC through the latest timestamp.
            if (track.getTimestamp(ts)) {
                long playUs = (ts.nanoTime + (burstFrame - ts.framePosition) * 1_000_000_000L / RATE) / 1000;
                System.out.println("burst " + c + " plays at " + playUs + " us");
            } else {
                System.out.println("burst " + c + " written at " + System.nanoTime() / 1000 + " us (no timestamp yet)");
            }
        }
        // Let the last cycle play out.
        Thread.sleep(300);
        track.stop();
        track.release();
        // AudioTrack leaves non-daemon threads behind: exit explicitly.
        System.exit(0);
    }
}
