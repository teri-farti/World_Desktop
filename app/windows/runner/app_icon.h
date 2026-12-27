#pragma once
#include <windows.h>
#include "resource.h"

// These handles are shared resources. Windows owns their lifetime.
inline HICON PlanetIcon(int size) {
  return static_cast<HICON>(LoadImageW(GetModuleHandleW(nullptr),
      MAKEINTRESOURCEW(IDI_APP_ICON), IMAGE_ICON, size, size, LR_SHARED));
}

void SetPlanetIcons(HWND window, UINT dpi);
