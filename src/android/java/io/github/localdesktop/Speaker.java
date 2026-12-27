package io.github.localdesktop;

import android.app.Activity;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioTrack;
import android.os.Build;
import android.os.Process;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.system.StructPollfd;
import android.util.Log;

import java.io.FileInputStream;
import java.io.IOException;
import java.nio.ByteBuffer;

/** Plays the guest's sound: 48 kHz stereo float, which its sound server writes to a FIFO. */
public final class Speaker {
    private static final String TAG = "Speaker";
    /** In bytes. */
    private static final int FRAME = 8;
    /** What PulseAudio writes at once. */
    private static final ByteBuffer CHUNK = ByteBuffer.allocateDirect(4096);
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
                try (FileInputStream in = new FileInputStream(fifo)) {
                    forward(in);
                } catch (IOException | InterruptedException | ErrnoException | RuntimeException e) {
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

    private static void forward(FileInputStream in) throws IOException, InterruptedException, ErrnoException {
        StructPollfd fifo = new StructPollfd();
        fifo.fd = in.getFD();
        fifo.events = (short) OsConstants.POLLIN;
        StructPollfd[] fifos = {fifo};
        AudioTrack track = open();
        int written = 0;
        long time = 0;
        while (true) {
            Os.poll(fifos, -1);
            synchronized (LOCK) {
                while (paused) {
                    LOCK.wait();
                }
            }
            // An empty track only starts once it is full. Fill it with silence: the guest's programs
            // don't have that much sound ready, so PulseAudio would leave gaps in it.
            if (written == track.getPlaybackHeadPosition()) {
                int size = track.getBufferSizeInFrames() * FRAME + CHUNK.capacity();
                written += track.write(ByteBuffer.allocate(size), size, AudioTrack.WRITE_BLOCKING) / FRAME;
            }
            CHUNK.clear();
            int size = in.getChannel().read(CHUNK);
            CHUNK.flip();
            // Nothing arrives while the guest is silent, so catch up with the clock after that.
            time = Math.max(time + size / FRAME * 1000 / 48, System.nanoTime() / 1000);
            WirelessAudioEncoder.feedPcm(CHUNK, time);
            // Blocks until there is room, which paces the guest's sound server.
            if (track.write(CHUNK, size, AudioTrack.WRITE_BLOCKING) < 0) {
                track.release();
                track = open();
                written = 0;
            } else {
                written += size / FRAME;
            }
        }
    }

    private static AudioTrack open() {
        AudioTrack.Builder builder = new AudioTrack.Builder()
                .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(AudioAttributes.USAGE_MEDIA)
                        .build())
                .setAudioFormat(new AudioFormat.Builder()
                        .setSampleRate(48000)
                        .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                        .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                        .build());
        if (Build.VERSION.SDK_INT >= 26) {
            builder.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY);
        }
        AudioTrack track = builder.build();
        track.play();
        return track;
    }
}
