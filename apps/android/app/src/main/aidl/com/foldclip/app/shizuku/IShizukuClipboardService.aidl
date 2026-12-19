package com.foldclip.app.shizuku;

import com.foldclip.app.shizuku.IShizukuClipboardCallback;

interface IShizukuClipboardService {
    void registerListener(IShizukuClipboardCallback callback) = 1;
    void unregisterListener(IShizukuClipboardCallback callback) = 2;
    boolean isListening() = 3;
    void destroy() = 16777114; // Destroy method defined by Shizuku server
}
