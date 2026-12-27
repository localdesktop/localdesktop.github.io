package io.github.localdesktop;

import android.app.Activity;
import android.content.Context;
import android.graphics.pdf.PdfRenderer;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.os.ParcelFileDescriptor;
import android.print.PageRange;
import android.print.PrintAttributes;
import android.print.PrintAttributes.MediaSize;
import android.print.PrintDocumentAdapter;
import android.print.PrintDocumentInfo;
import android.print.PrintManager;
import android.util.Log;
import android.widget.Toast;
import java.io.FileInputStream;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.channels.FileChannel;

/** Opens Android's print dialog for a PDF. */
final class Printing extends PrintDocumentAdapter {
    private static final MediaSize[] PAPERS = {
        MediaSize.ISO_A4, MediaSize.NA_LETTER, MediaSize.NA_LEGAL, MediaSize.NA_TABLOID,
        MediaSize.ISO_A3, MediaSize.ISO_A5, MediaSize.ISO_A6, MediaSize.JIS_B5,
    };

    private final ParcelFileDescriptor pdf;
    private final PrintDocumentInfo info;

    private Printing(ParcelFileDescriptor pdf, PrintDocumentInfo info) {
        this.pdf = pdf;
        this.info = info;
    }

    static void print(final Activity activity, int file, String title) {
        final String name = title.isEmpty() ? "Document" : title;
        final PrintAttributes.Builder attributes = new PrintAttributes.Builder();
        final PrintDocumentInfo.Builder info = new PrintDocumentInfo.Builder(name);
        final ParcelFileDescriptor pdf = ParcelFileDescriptor.adoptFd(file);
        try (PdfRenderer pages = new PdfRenderer(pdf.dup());
                PdfRenderer.Page page = pages.openPage(0)) {
            info.setPageCount(pages.getPageCount());
            MediaSize paper = paper(page.getWidth(), page.getHeight());
            if (paper != null) {
                attributes.setMediaSize(paper);
            }
        } catch (IOException | RuntimeException e) {
            // Android would end the app over it.
            Log.w("Printing", "Failed to read the PDF", e);
            activity.runOnUiThread(new Runnable() {
                @Override
                public void run() {
                    String problem = name + " is damaged or has a password";
                    Toast.makeText(activity, problem, Toast.LENGTH_LONG).show();
                }
            });
            return;
        }
        activity.runOnUiThread(new Runnable() {
            @Override
            public void run() {
                PrintManager manager =
                        (PrintManager) activity.getSystemService(Context.PRINT_SERVICE);
                manager.print(name, new Printing(pdf, info.build()), attributes.build());
            }
        });
    }

    /** The paper that a page of this size, in points, is for. */
    private static MediaSize paper(int width, int height) {
        for (MediaSize paper : PAPERS) {
            if (Math.abs(paper.getWidthMils() * 72 / 1000 - Math.min(width, height)) <= 3
                    && Math.abs(paper.getHeightMils() * 72 / 1000 - Math.max(width, height)) <= 3) {
                return width > height ? paper.asLandscape() : paper;
            }
        }
        return null;
    }

    @Override
    public void onLayout(
            PrintAttributes before,
            PrintAttributes now,
            CancellationSignal cancellation,
            LayoutResultCallback callback,
            Bundle extras) {
        callback.onLayoutFinished(info, false);
    }

    @Override
    public void onWrite(
            PageRange[] pages,
            final ParcelFileDescriptor destination,
            CancellationSignal cancellation,
            final WriteResultCallback callback) {
        new Thread() {
            @Override
            public void run() {
                try (FileChannel output =
                        new FileOutputStream(destination.getFileDescriptor()).getChannel()) {
                    FileChannel input = new FileInputStream(pdf.getFileDescriptor()).getChannel();
                    // A pipe doesn't take it all at once.
                    for (long done = 0; done < input.size(); ) {
                        done += input.transferTo(done, input.size() - done, output);
                    }
                    callback.onWriteFinished(new PageRange[] {PageRange.ALL_PAGES});
                } catch (IOException e) {
                    Log.w("Printing", "Failed to hand over the PDF", e);
                    callback.onWriteFailed(null);
                }
            }
        }.start();
    }

    @Override
    public void onFinish() {
        try {
            pdf.close();
        } catch (IOException e) {
            Log.w("Printing", "Failed to close the PDF", e);
        }
    }
}
