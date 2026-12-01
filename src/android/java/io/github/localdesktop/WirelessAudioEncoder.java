package io.github.localdesktop;

import android.media.MediaCodec;
import android.media.MediaFormat;
import android.os.Build;
import android.util.Log;

import java.nio.ByteBuffer;

/**
 * Encodes 48 kHz stereo S16LE PCM frames captured from PipeWire into raw RFC 7587 Opus packets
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

    public static boolean start(int sampleRate, int channels) {
        if (Build.VERSION.SDK_INT < 29) {
            return false;
        }
        stop();

        synchronized (LOCK) {
            try {
                MediaFormat format = MediaFormat.createAudioFormat(
                        MediaFormat.MIMETYPE_AUDIO_OPUS, sampleRate, channels);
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
                Log.i(TAG, "Started Opus encoder " + sampleRate + "Hz " + channels + "ch");
                return true;
            } catch (Throwable t) {
                Log.w(TAG, "Failed to start Opus MediaCodec encoder", t);
                releaseLocked();
                return false;
            }
        }
    }

    public static void feedPcm(byte[] pcmS16Le, long ptsUs) {
        if (!running || pcmS16Le == null || pcmS16Le.length == 0) {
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
                input.clear();
                int len = Math.min(pcmS16Le.length, input.remaining());
                input.put(pcmS16Le, 0, len);
                codec.queueInputBuffer(index, 0, len, ptsUs, 0);
            } catch (Throwable t) {
                if (running) {
                    Log.w(TAG, "Opus feedPcm error", t);
                }
            }
        }
    }

    public static void stop() {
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
