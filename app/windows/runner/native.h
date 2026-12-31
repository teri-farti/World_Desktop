#pragma once
#include <flutter/flutter_engine.h>
#include <windows.h>
void StartNative(HWND window, flutter::FlutterEngine* engine);
void StopNative();
bool StartInTray();
bool HandleNative(UINT message, WPARAM w, LPARAM l);
