package com.foldclip.app.shizuku;

import android.os.ParcelFileDescriptor;

oneway interface IShizukuClipboardCallback {
    void onClipboardEvent(
        String sourcePackage,
        boolean sensitive,
        String text,
        String imageUri,
        String imageMimeType,
        ParcelFileDescriptor imageFd
    );
    void onClipboardError(String message);
}
