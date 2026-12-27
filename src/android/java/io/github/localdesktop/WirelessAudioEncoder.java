package io.github.localdesktop;

import android.app.Activity;
import android.media.MediaCodec;
import android.media.MediaFormat;
import android.util.Log;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.FloatBuffer;
import java.nio.ShortBuffer;

/**
 * Encodes the 48 kHz stereo float samples played by {@link Speaker} into raw RFC 7587 Opus packets
 * using Android's built-in {@code audio/opus} {@link MediaCodec} encoder (Android 10 / API 29+).
 */
public final class WirelessAudioEncoder {
    private static final String TAG = "WirelessAudioEncoder";
    private static final int BITRATE_BPS = 128_000;

    static {
        System.loadLibrary("localdesktop");
    }

    private static final Object LOCK = new Object();
    private static MediaCodec codec;
    private static Thread drainThread;
    private static volatile boolean running;

    private WirelessAudioEncoder() {}

    public static void start(Activity activity) {
        stop();

        synchronized (LOCK) {
            try {
                MediaFormat format = MediaFormat.createAudioFormat(
                        MediaFormat.MIMETYPE_AUDIO_OPUS, 48000, 2);
                format.setInteger(MediaFormat.KEY_BIT_RATE, BITRATE_BPS);
                format.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 16384);

                final MediaCodec encoder = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_OPUS);
                encoder.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
                encoder.start();

                codec = encoder;
                running = true;
                drainThread = new Thread(new Runnable() {
                    @Override
                    public void run() {
                        drainLoop(encoder);
                    }
                }, "wireless-opus-drain");
                drainThread.start();
                Log.i(TAG, "Started Opus encoder");
            } catch (Throwable t) {
                Log.w(TAG, "Failed to start Opus MediaCodec encoder", t);
                running = false;
                releaseLocked();
            }
        }
    }

    public static void feedPcm(ByteBuffer pcm, long ptsUs) {
        if (!running) {
            return;
        }
        synchronized (LOCK) {
            if (!running || codec == null) {
                return;
            }
            try {
                int index = codec.dequeueInputBuffer(5_000);
                if (index < 0) {
                    return;
                }
                ByteBuffer input = codec.getInputBuffer(index);
                if (input == null) {
                    codec.queueInputBuffer(index, 0, 0, ptsUs, 0);
                    return;
                }
                // Android's encoder only takes 16 bit.
                FloatBuffer from = pcm.order(ByteOrder.LITTLE_ENDIAN).asFloatBuffer();
                ShortBuffer to = input.order(ByteOrder.LITTLE_ENDIAN).asShortBuffer();
                while (from.hasRemaining()) {
                    to.put((short) Math.max(-32768, Math.min(32767, from.get() * 32768)));
                }
                codec.queueInputBuffer(index, 0, to.position() * 2, ptsUs, 0);
            } catch (Throwable t) {
                if (running) {
                    Log.w(TAG, "Opus feedPcm error", t);
                }
            }
        }
    }

    public static void stop(Activity activity) {
        stop();
    }

    private static void stop() {
        running = false;
        Thread threadToJoin;
        synchronized (LOCK) {
            threadToJoin = drainThread;
            drainThread = null;
            releaseLocked();
        }
        if (threadToJoin != null && threadToJoin != Thread.currentThread()) {
            try {
                threadToJoin.join(500);
            } catch (InterruptedException ignored) {
                Thread.currentThread().interrupt();
            }
        }
    }

    private static void releaseLocked() {
        if (codec != null) {
            try {
                codec.stop();
            } catch (Throwable ignored) {}
            try {
                codec.release();
            } catch (Throwable ignored) {}
            codec = null;
        }
    }

    private static void drainLoop(MediaCodec encoder) {
        MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        while (running) {
            int outIndex;
            try {
                outIndex = encoder.dequeueOutputBuffer(info, 25_000);
            } catch (Throwable t) {
                if (running) {
                    Log.w(TAG, "Opus dequeueOutputBuffer stopped", t);
                }
                break;
            }
            if (outIndex < 0) {
                continue;
            }
            try {
                boolean isConfig = (info.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0;
                if (!isConfig && info.size > 0) {
                    ByteBuffer buf = encoder.getOutputBuffer(outIndex);
                    if (buf != null) {
                        buf.position(info.offset);
                        buf.limit(info.offset + info.size);
                        byte[] packet = new byte[info.size];
                        buf.get(packet);
                        nativeOnEncodedAudio(packet, info.presentationTimeUs);
                    }
                }
            } catch (Throwable t) {
                if (running) {
                    Log.w(TAG, "Opus output read error", t);
                }
            } finally {
                try {
                    encoder.releaseOutputBuffer(outIndex, false);
                } catch (Throwable ignored) {}
            }
        }
    }

    private static native void nativeOnEncodedAudio(byte[] data, long ptsUs);
}
