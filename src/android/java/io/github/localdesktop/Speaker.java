package io.github.localdesktop;

import android.app.Activity;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioTrack;
import android.os.Build;
import android.os.Process;
import android.util.Log;

import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.Arrays;

/** Plays the guest's sound: 48 kHz stereo S16LE, which its sound server writes to a FIFO. */
public final class Speaker {
    private static final String TAG = "Speaker";
    /** 20 ms, the frame size of the wireless display's Opus encoder. */
    private static final byte[] CHUNK = new byte[3840];
    private static final Object LOCK = new Object();
    private static boolean started;
    private static boolean paused;

    private Speaker() {}

    public static void play(Activity activity, final String fifo) {
        synchronized (LOCK) {
            paused = false;
            LOCK.notifyAll();
            if (started) {
                return;
            }
            started = true;
        }
        new Thread(new Runnable() {
            @Override
            public void run() {
                Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO);
                try (InputStream in = new FileInputStream(fifo)) {
                    forward(in);
                } catch (IOException | InterruptedException | RuntimeException e) {
                    Log.e(TAG, "Sound stopped", e);
                    synchronized (LOCK) {
                        started = false;
                    }
                }
            }
        }, "speaker").start();
    }

    /** With nobody reading the FIFO, whatever plays in the guest waits too. */
    public static void pause(Activity activity) {
        synchronized (LOCK) {
            paused = true;
        }
    }

    private static void forward(InputStream in) throws IOException, InterruptedException {
        AudioTrack track = open();
        long time = 0;
        // A track only starts once its buffer is full, so silence has to push out short sounds.
        int silence = 0;
        while (true) {
            int filled = 0;
            while (filled < CHUNK.length && !((filled > 0 || silence > 0) && isQuiet(in))) {
                filled += in.read(CHUNK, filled, CHUNK.length - filled);
            }
            Arrays.fill(CHUNK, filled, CHUNK.length, (byte) 0);
            silence = filled > 0 ? track.getBufferSizeInFrames() * 4 : silence - CHUNK.length;
            synchronized (LOCK) {
                while (paused) {
                    LOCK.wait();
                }
            }
            // Nothing arrives while the guest is silent, so catch up with the clock after that.
            time = Math.max(time + 20_000, System.nanoTime() / 1000);
            WirelessAudioEncoder.feedPcm(CHUNK, time);
            // Blocks until there is room, which paces the guest's sound server.
            if (track.write(CHUNK, 0, CHUNK.length) < 0) {
                track.release();
                track = open();
            }
        }
    }

    /** The pipe doesn't run dry while something plays, so 20 ms without data is the end of it. */
    private static boolean isQuiet(InputStream in) throws IOException, InterruptedException {
        if (in.available() > 0) {
            return false;
        }
        Thread.sleep(20);
        return in.available() == 0;
    }

    private static AudioTrack open() {
        AudioTrack.Builder builder = new AudioTrack.Builder()
                .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .build())
                .setAudioFormat(new AudioFormat.Builder()
                        .setSampleRate(48000)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                        .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                        .build());
        if (Build.VERSION.SDK_INT >= 26) {
            builder.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY);
        }
        AudioTrack track = builder.build();
        track.play();
        return track;
    }
}
