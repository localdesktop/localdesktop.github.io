package io.github.localdesktop;

import android.app.Activity;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaRecorder;
import android.os.Process;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.system.StructPollfd;
import android.util.Log;

import java.io.FileDescriptor;
import java.io.FileInputStream;
import java.io.IOException;
import java.io.InputStream;
import java.util.Arrays;

/** Records for the guest: 48 kHz mono S16LE, which its sound server reads from a FIFO. */
public final class Microphone {
    static {
        System.loadLibrary("localdesktop");
    }

    private static final String TAG = "Microphone";
    private static final int RATE = 48000;
    /** 10 ms. */
    private static final int CHUNK = 960;

    private Microphone() {}

    public static void start(final Activity activity, final String fifo) {
        new Thread(new Runnable() {
            @Override
            public void run() {
                Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO);
                try {
                    serve(activity, fifo);
                } catch (ErrnoException | IOException | InterruptedException e) {
                    Log.e(TAG, "The sound server is gone", e);
                }
            }
        }, "microphone").start();
    }

    /** The sound server only reads while a program records. Otherwise the pipe is full. */
    private static void serve(Activity activity, String fifo)
            throws ErrnoException, IOException, InterruptedException {
        StructPollfd pipe = new StructPollfd();
        pipe.fd = Os.open(fifo, OsConstants.O_WRONLY | OsConstants.O_NONBLOCK, 0);
        pipe.events = (short) OsConstants.POLLOUT;
        byte[] chunk = new byte[CHUNK];
        while (true) {
            while (write(pipe.fd, chunk)) {}
            Os.poll(new StructPollfd[] {pipe}, -1);
            // Fails if that was because the sound server ended.
            write(pipe.fd, chunk);
            nativeOnUse(true);
            try {
                record(activity, pipe.fd);
            } finally {
                nativeOnUse(false);
            }
            // The next recording must not start with the end of this one.
            try (InputStream old = new FileInputStream(fifo)) {
                old.read(new byte[old.available()]);
            }
        }
    }

    /**
     * Until nobody took anything for a second. Silence until the user allows more, and while no
     * screen shows the desktop.
     */
    private static void record(Activity activity, FileDescriptor pipe)
            throws ErrnoException, IOException, InterruptedException {
        byte[] chunk = new byte[CHUNK];
        AudioRecord record = null;
        boolean asked = false;
        try {
            int full = 0;
            for (int turn = 0; full < 100; turn++) {
                boolean may = nativeMayRecord();
                if (record != null && !may) {
                    record.release();
                    record = null;
                }
                if (record == null && may && turn % 50 == 0) {
                    if (Bridges.state(activity, "Microphone") == 1) {
                        record = open();
                    } else if (!asked) {
                        asked = Bridges.need(activity, "Microphone");
                    }
                }
                if (record == null || record.read(chunk, 0, CHUNK) != CHUNK) {
                    Arrays.fill(chunk, (byte) 0);
                    Thread.sleep(10);
                }
                full = write(pipe, chunk) ? 0 : full + 1;
            }
        } finally {
            if (record != null) {
                record.release();
            }
        }
    }

    /** Whether there was room. */
    private static boolean write(FileDescriptor pipe, byte[] chunk)
            throws ErrnoException, IOException {
        try {
            return Os.write(pipe, chunk, 0, CHUNK) == CHUNK;
        } catch (ErrnoException e) {
            if (e.errno == OsConstants.EAGAIN) {
                return false;
            }
            throw e;
        }
    }

    /** With this source, Android removes echo and noise. Null while it can't record. */
    private static AudioRecord open() {
        int mono = AudioFormat.CHANNEL_IN_MONO;
        int encoding = AudioFormat.ENCODING_PCM_16BIT;
        int size = Math.max(AudioRecord.getMinBufferSize(RATE, mono, encoding), 8 * CHUNK);
        int source = MediaRecorder.AudioSource.VOICE_COMMUNICATION;
        AudioRecord record = new AudioRecord(source, RATE, mono, encoding, size);
        if (record.getState() == AudioRecord.STATE_INITIALIZED) {
            record.startRecording();
        }
        if (record.getRecordingState() == AudioRecord.RECORDSTATE_RECORDING) {
            return record;
        }
        record.release();
        return null;
    }

    private static native boolean nativeMayRecord();

    private static native void nativeOnUse(boolean on);
}
