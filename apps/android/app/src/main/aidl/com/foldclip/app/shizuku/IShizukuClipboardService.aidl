package com.foldclip.app.shizuku;

import com.foldclip.app.shizuku.IShizukuClipboardCallback;

interface IShizukuClipboardService {
    void registerListener(IShizukuClipboardCallback callback);
    void unregisterListener(IShizukuClipboardCallback callback);
    boolean isListening();
    void destroy() = 16777114;
}
