#include "native.h"
#include "app_icon.h"
#include "utils.h"
#include "video.h"
#include <flutter/method_channel.h>
#include <flutter/standard_method_codec.h>
#include <shellapi.h>
#include <algorithm>
#include <vector>

namespace video {
FlutterDesktopTextureRegistrarRef registry;
}
namespace {
using V = flutter::EncodableValue;
using Map = flutter::EncodableMap;
using List = flutter::EncodableList;
using Channel = flutter::MethodChannel<V>;
using video::Output;
using video::registry;
std::unique_ptr<Channel> channel;
HWND root;
Install install;
std::map<std::string, std::shared_ptr<Output>> outputs;
std::mutex outputsLock;
NOTIFYICONDATAW tray{};
bool trayReady = false;
bool keepRunning = false;
constexpr UINT trayEvent = WM_APP + 37;
const V& field(const Map& row, const char* key) { return row.at(V(key)); }
const std::string& str(const Map& row, const char* key) {
  return std::get<std::string>(field(row, key));
}
bool flag(const Map& row, const char* key) {
  return std::get<bool>(field(row, key));
}
void invoke(const char* method, const V& value) {
  channel->InvokeMethod(method, std::make_unique<V>(value));
}

int64_t submit(const uint8_t* id, uint32_t kind, uint32_t w, uint32_t h,
               const uint8_t* data, size_t length) {
  std::shared_ptr<Output> output;
  {
    std::lock_guard<std::mutex> lock(outputsLock);
    auto it = outputs.find(SessionKey(id));
    if (it == outputs.end()) return -1;
    output = it->second;
  }
  if (output->w != w || output->h != h) return -1;
  struct Apartment {
    HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    ~Apartment() {
      if (SUCCEEDED(hr)) CoUninitialize();
    }
  };
  thread_local Apartment apartment;
  if (!output->upload(kind, data, length)) return -1;
  return FlutterDesktopTextureRegistrarMarkExternalTextureFrameAvailable(
             registry, output->texture)
             ? output->texture
             : -1;
}

void release(const std::string& key) {
  auto it = outputs.find(key);
  if (it == outputs.end()) return;
  auto keep = new std::shared_ptr<Output>(it->second);
  outputs.erase(it);
  if (IsWindow((*keep)->popup)) DestroyWindow((*keep)->popup);
  FlutterDesktopTextureRegistrarUnregisterExternalTexture(
      registry, (*keep)->texture,
      [](void* p) { delete static_cast<std::shared_ptr<Output>*>(p); }, keep);
}
struct Mark {
  double x, y;
  ULONGLONG until;
  bool laser;
};
struct Bar {
  std::string id;
  HWND panel = nullptr, overlay = nullptr, target = nullptr;
  HMONITOR monitor = nullptr;
  std::wstring name;
  bool control = false, swap = false;
  bool mic = false, listening = false, micBlocked = false, audioBlocked = false;
  std::vector<Mark> marks;
  ~Bar() {
    DestroyWindow(panel);
    DestroyWindow(overlay);
  }
  void place() {
    RECT rect{};
    MONITORINFO info{};
    info.cbSize = sizeof(info);
    if (target && IsWindow(target) && !IsIconic(target))
      GetWindowRect(target, &rect);
    else if (monitor && GetMonitorInfoW(monitor, &info))
      rect = info.rcMonitor;
    else {
      ShowWindow(overlay, SW_HIDE);
      return;
    }
    SetWindowPos(overlay, HWND_TOPMOST, rect.left, rect.top,
                 rect.right - rect.left, rect.bottom - rect.top,
                 SWP_SHOWWINDOW | SWP_NOACTIVATE);
  }
  static LRESULT CALLBACK proc(HWND window, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NCCREATE)
      SetWindowLongPtrW(
          window, GWLP_USERDATA,
          reinterpret_cast<LONG_PTR>(
              reinterpret_cast<CREATESTRUCT*>(lp)->lpCreateParams));
    auto bar = reinterpret_cast<Bar*>(GetWindowLongPtrW(window, GWLP_USERDATA));
    if (!bar) return DefWindowProcW(window, msg, wp, lp);
    bool top = window == bar->panel;
    if (msg == WM_CLOSE || msg == WM_SYSCOMMAND) return 0;
    if (msg == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    if (msg == WM_LBUTTONUP && top) {
      RECT bounds{};
      GetClientRect(window, &bounds);
      int x = MulDiv(LOWORD(lp), bar->swap ? 620 : 522, bounds.right);
      if (x >= 522 && bar->swap)
        invoke("swap", V());
      else if (x >= 414)
        invoke("killAll", V());
      else if (x >= 318) {
        if (bar->control) invoke("pause", V(bar->id));
      } else if (x >= 240)
        invoke("muteMic", V(bar->id));
      else if (x >= 162)
        invoke("muteAudio", V(bar->id));
      return 0;
    }
    if (msg == WM_TIMER && !top) {
      auto& marks = bar->marks;
      marks.erase(std::remove_if(marks.begin(), marks.end(),
                                 [](const Mark& m) {
                                   return GetTickCount64() >= m.until;
                                 }),
                  marks.end());
      if (marks.empty()) {
        KillTimer(window, 1);
        ShowWindow(window, SW_HIDE);
      } else {
        bar->place();
        InvalidateRect(window, nullptr, FALSE);
      }
      return 0;
    }
    if (msg == WM_PAINT) {
      PAINTSTRUCT ps;
      HDC dc = BeginPaint(window, &ps);
      RECT rect;
      GetClientRect(window, &rect);
      SetBkMode(dc, TRANSPARENT);
      SetTextColor(dc, RGB(242, 248, 255));
      HBRUSH bg = CreateSolidBrush(top ? RGB(19, 31, 44) : RGB(0, 0, 0));
      FillRect(dc, &rect, bg);
      DeleteObject(bg);
      if (top) {
        SetMapMode(dc, MM_ANISOTROPIC);
        SetWindowExtEx(dc, bar->swap ? 620 : 522, 44, nullptr);
        SetViewportExtEx(dc, rect.right, rect.bottom, nullptr);
        HFONT font = CreateFontW(-15, 0, 0, 0, FW_MEDIUM, FALSE, FALSE, FALSE,
            DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
            CLEARTYPE_QUALITY, DEFAULT_PITCH, L"Segoe UI");
        auto previous = SelectObject(dc, font);
        DrawIconEx(dc, 8, 10, PlanetIcon(MulDiv(24, rect.bottom, 44)), 24, 24,
                   0, nullptr, DI_NORMAL);
        if (bar->swap) {
          RECT swap = {522, 0, 620, 44};
          DrawTextW(dc, L"P1 ↔ P2", -1, &swap,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER);
        }
        RECT label = {38, 0, 158, 44};
        DrawTextW(dc, bar->name.c_str(), -1, &label,
                  DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX);
        RECT listen = {162, 0, 240, 44}, mic = {240, 0, 318, 44};
        const auto status = [&](RECT& box, bool blocked, bool active,
                                const wchar_t* on, const wchar_t* off, const wchar_t* lock) {
          SetTextColor(dc, active ? RGB(108,235,197) : blocked ? RGB(255,131,136) : RGB(179,194,212));
          DrawTextW(dc, blocked ? lock : active ? on : off, -1, &box,
                    DT_CENTER | DT_SINGLELINE | DT_VCENTER);
        };
        status(listen, bar->audioBlocked, bar->listening, L"Звук ВКЛ", L"Звук —", L"Звук ×");
        status(mic, bar->micBlocked, bar->mic, L"MIC ON", L"MIC OFF", L"MIC ×");
        RECT pause = {318, 0, 414, 44}, stop = {414, 0, 522, 44};
        SetTextColor(dc, RGB(108, 235, 197));
        DrawTextW(dc, bar->control ? L"Отозвать" : L"Просмотр", -1, &pause,
                  DT_CENTER | DT_SINGLELINE | DT_VCENTER);
        HBRUSH red = CreateSolidBrush(RGB(179, 39, 57));
        FillRect(dc, &stop, red);
        DeleteObject(red);
        SetTextColor(dc, RGB(255, 255, 255));
        DrawTextW(dc, L"Стоп всем", -1, &stop,
                  DT_CENTER | DT_SINGLELINE | DT_VCENTER);
        SelectObject(dc, previous);
        DeleteObject(font);
      } else {
        for (auto& mark : bar->marks) {
          int x = static_cast<int>(mark.x * rect.right),
              y = static_cast<int>(mark.y * rect.bottom);
          auto brush = CreateSolidBrush(mark.laser ? RGB(255, 77, 65)
                                                   : RGB(96, 227, 187));
          auto old = SelectObject(dc, brush);
          Ellipse(dc, x - 6, y - 6, x + 6, y + 6);
          SelectObject(dc, old);
          DeleteObject(brush);
        }
      }
      EndPaint(window, &ps);
      return 0;
    }
    return DefWindowProcW(window, msg, wp, lp);
  }
};
std::map<std::string, std::unique_ptr<Bar>> bars;
void indicators(const List& rows) {
  bars.clear();
  const int dpi = static_cast<int>(GetDpiForSystem());
  int y = MulDiv(12, dpi, 96);
  for (const auto& item : rows) {
    auto& row = std::get<Map>(item);
    auto bar = std::make_unique<Bar>();
    bar->id = str(row, "id");
    bar->control = flag(row, "control");
    bar->swap = flag(row, "swap");
    auto& name = str(row, "title");
    bar->name.resize(name.size() + 1);
    MultiByteToWideChar(CP_UTF8, 0, name.c_str(), -1, bar->name.data(),
                        static_cast<int>(bar->name.size()));
    bar->mic = flag(row, "mic");
    bar->listening = flag(row, "listening");
    bar->micBlocked = flag(row, "micBlocked");
    bar->audioBlocked = flag(row, "audioBlocked");
    if (flag(row, "paused")) bar->name = L"Пауза  " + bar->name;
    bar->target = reinterpret_cast<HWND>(field(row, "window").LongValue());
    bar->monitor =
        reinterpret_cast<HMONITOR>(field(row, "monitor").LongValue());
    DWORD flags = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    bar->panel = CreateWindowExW(flags, L"WDIndicator", L"", WS_POPUP, 12, y,
                                 MulDiv(bar->swap ? 620 : 522, dpi, 96),
                                 MulDiv(44, dpi, 96), nullptr, nullptr,
                                 GetModuleHandle(nullptr), bar.get());
    SetPlanetIcons(bar->panel, dpi);
    bar->overlay =
        CreateWindowExW(flags | WS_EX_TRANSPARENT | WS_EX_LAYERED,
                        L"WDIndicator", L"", WS_POPUP, 0, 0, 1, 1, nullptr,
                        nullptr, GetModuleHandle(nullptr), bar.get());
    SetLayeredWindowAttributes(bar->overlay, RGB(0, 0, 0), 0, LWA_COLORKEY);
    SetWindowDisplayAffinity(bar->panel, WDA_EXCLUDEFROMCAPTURE);
    SetWindowDisplayAffinity(bar->overlay, WDA_EXCLUDEFROMCAPTURE);
    ShowWindow(bar->panel, SW_SHOWNOACTIVATE);
    y += MulDiv(48, dpi, 96);
    auto id = bar->id;
    bars.emplace(id, std::move(bar));
  }
}
void transfer() {
  auto hwnd = GetForegroundWindow();
  DWORD pid = 0;
  GetWindowThreadProcessId(hwnd, &pid);
  if (pid == GetCurrentProcessId()) return;
  invoke("transfer", V(reinterpret_cast<int64_t>(
                         MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL))));
}
}  // namespace
void StartNative(HWND window, flutter::FlutterEngine* engine) {
  root = window;
  DragAcceptFiles(root, TRUE);
  MFStartup(MF_VERSION);
  WNDCLASSW cls{};
  cls.lpfnWndProc = Bar::proc;
  cls.hInstance = GetModuleHandle(nullptr);
  cls.hCursor = LoadCursor(nullptr, IDC_ARROW);
  cls.hIcon = PlanetIcon(32);
  cls.lpszClassName = L"WDIndicator";
  RegisterClassW(&cls);
  engine->GetGraphicsAdapter(video::adapter.ReleaseAndGetAddressOf());
  registry = FlutterDesktopRegistrarGetTextureRegistrar(
      engine->GetRegistrarForPlugin("WorldDesktop"));
  tray.cbSize = sizeof(tray);
  tray.hWnd = root;
  tray.uID = 1;
  tray.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
  tray.uCallbackMessage = trayEvent;
  tray.hIcon = PlanetIcon(GetSystemMetrics(SM_CXSMICON));
  wcscpy_s(tray.szTip, L"World Desktop");
  trayReady = Shell_NotifyIconW(NIM_ADD, &tray) != FALSE;
  channel =
      std::make_unique<Channel>(engine->messenger(), "world.desktop/native",
                                &flutter::StandardMethodCodec::GetInstance());
  channel->SetMethodCallHandler([](const auto& call, auto result) {
    auto& method = call.method_name();
    const auto& args = *call.arguments();
    if (method == "attach") {
      if (!install) {
        auto lib = GetModuleHandleW(L"wd_ffi.dll");
        FARPROC addr = lib ? GetProcAddress(lib, "wd_texture_submit") : nullptr;
        memcpy(&install, &addr, sizeof(install));
        if (!install) {
          result->Error("library", "wd_texture_submit");
          return;
        }
        install(submit);
      }
      auto& row = std::get<Map>(args);
      auto output = std::make_shared<Output>();
      if (!output->init(static_cast<UINT>(field(row, "width").LongValue()),
                        static_cast<UINT>(field(row, "height").LongValue()),
                        static_cast<UINT>(field(row, "fps").LongValue()))) {
        result->Error("gpu", "D3D11");
        return;
      }
      std::lock_guard<std::mutex> lock(outputsLock);
      auto& id = str(row, "id");
      release(id);
      outputs[id] = output;
      result->Success(V("D3D11"));
      return;
    } else if (method == "detach" || method == "popout") {
      std::lock_guard<std::mutex> lock(outputsLock);
      auto& key = std::get<std::string>(args);
      if (method == "detach")
        release(key);
      else if (!outputs.count(key) || !outputs[key]->popout()) {
        result->Error("window", "DXGI");
        return;
      }
    } else if (method == "pick") {
      HWND previous = GetForegroundWindow();
      POINT pt;
      GetCursorPos(&pt);
      HMENU menu = CreatePopupMenu();
      auto& items = std::get<List>(args);
      UINT number = 0;
      for (const auto& item : items) {
        auto& title = std::get<std::string>(item);
        std::wstring label(title.size() + 1, L'\0');
        MultiByteToWideChar(CP_UTF8, 0, title.c_str(), -1, label.data(),
                            static_cast<int>(label.size()));
        AppendMenuW(menu, MF_STRING, ++number, label.c_str());
      }
      SetForegroundWindow(root);
      int pick = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x,
                                pt.y, 0, root, nullptr);
      DestroyMenu(menu);
      if (!SetForegroundWindow(previous) || GetForegroundWindow() != previous)
        pick = 0;
      result->Success(V(pick - 1));
      return;
    } else if (method == "indicators")
      indicators(std::get<List>(args));
    else if (method == "mark") {
      auto& event = std::get<Map>(args);
      auto it = bars.find(str(event, "id"));
      if (it != bars.end()) {
        auto& bar = *it->second;
        bool laser = event.count(V("Pointer")) != 0;
        auto& pos = std::get<Map>(field(event, laser ? "Pointer" : "Mark"));
        if (laser)
          bar.marks.erase(std::remove_if(bar.marks.begin(), bar.marks.end(),
                                         [](const Mark& m) { return m.laser; }),
                          bar.marks.end());
        if (bar.marks.size() >= 256) bar.marks.erase(bar.marks.begin());
        bar.marks.push_back(
            {std::get<double>(field(pos, "x")),
             std::get<double>(field(pos, "y")),
             GetTickCount64() +
                 (laser ? 400 : field(pos, "ttl_ms").LongValue()),
             laser});
        bar.place();
        SetTimer(bar.overlay, 1, 32, nullptr);
        InvalidateRect(bar.overlay, nullptr, FALSE);
      }
    } else if (method == "startup") {
      constexpr auto run = L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
      constexpr auto name = L"WorldDesktop";
      wchar_t path[260]{};
      const DWORD len = GetModuleFileNameW(nullptr, path, 260);
      if (!len || len >= 258) {
        result->Error("startup", "Проверьте длину пути к приложению");
        return;
      }
      const std::wstring previous = L"\"" + std::wstring(path) + L"\"";
      const std::wstring command = previous + L" --tray";
      if (command.size() >= 260) {
        result->Error("startup", "Слишком длинный путь для запуска в трее");
        return;
      }
      if (auto enabled = std::get_if<bool>(&args)) {
        const auto status = *enabled
            ? RegSetKeyValueW(HKEY_CURRENT_USER, run, name, REG_SZ,
                              command.c_str(), static_cast<DWORD>(
                                  (command.size() + 1) * sizeof(wchar_t)))
            : RegDeleteKeyValueW(HKEY_CURRENT_USER, run, name);
        if (status != ERROR_SUCCESS && (*enabled || status != ERROR_FILE_NOT_FOUND)) {
          result->Error("startup", "Не удалось изменить автозапуск");
          return;
        }
      }
      wchar_t current[261]{};
      DWORD size = sizeof(current);
      auto status = RegGetValueW(HKEY_CURRENT_USER, run, name, RRF_RT_REG_SZ,
                                 nullptr, current, &size);
      keepRunning = status == ERROR_SUCCESS && command == current;
      result->Success(flutter::EncodableValue(keepRunning ||
          (status == ERROR_SUCCESS && previous == current)));
      return;
    } else if (method == "hotkey") {
      UnregisterHotKey(root, 1);
      if (!RegisterHotKey(root, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
                          std::get<std::string>(args)[0])) {
        result->Error("hotkey", "Сочетание занято");
        return;
      }
    } else {
      result->NotImplemented();
      return;
    }
    result->Success();
  });
}
bool StartInTray() {
  const auto args = GetCommandLineArguments();
  return trayReady && std::find(args.begin(), args.end(), "--tray") != args.end();
}
bool HandleNative(UINT message, WPARAM w, LPARAM l) {
  if (message == WM_CLOSE && keepRunning && trayReady && channel) {
    ShowWindow(root, SW_HIDE);
    return true;
  }
  static const UINT taskbarCreated = RegisterWindowMessageW(L"TaskbarCreated");
  if (message == taskbarCreated && channel) {
    trayReady = Shell_NotifyIconW(NIM_ADD, &tray) != FALSE;
    if (!trayReady && !IsWindowVisible(root)) ShowWindow(root, SW_RESTORE);
    return true;
  }
  if (message == WM_DROPFILES) {
    auto drop = reinterpret_cast<HDROP>(w);
    const UINT count = DragQueryFileW(drop, 0xFFFFFFFF, nullptr, 0);
    List paths;
    // The UI rejects over-sized batches before opening any files.
    for (UINT i = 0; i < count && i < 17; ++i) {
      auto length = DragQueryFileW(drop, i, nullptr, 0);
      std::vector<wchar_t> path(length + 1);
      if (DragQueryFileW(drop, i, path.data(), length + 1))
        paths.emplace_back(Utf8FromUtf16(path.data()));
    }
    DragFinish(drop);
    if (channel && !paths.empty()) invoke("drop", V(paths));
    return true;
  }
  if (message == WM_HOTKEY && w == 1) {
    transfer();
    return true;
  }
  if (message == trayEvent && l == WM_LBUTTONUP) {
    ShowWindow(root, SW_RESTORE);
    SetForegroundWindow(root);
    return true;
  }
  if (message == trayEvent && l == WM_RBUTTONUP) {
    POINT pt;
    GetCursorPos(&pt);
    HWND previous = GetForegroundWindow();
    HMENU menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, 1, L"Отправить активное окно");
    AppendMenuW(menu, MF_STRING, 2, L"Вернуть окно");
    AppendMenuW(menu, MF_STRING, 3, L"Открыть World Desktop");
    AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
    AppendMenuW(menu, MF_STRING, 4, L"Завершить сеансы и выйти");
    SetForegroundWindow(root);
    int choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x,
                                pt.y, 0, root, nullptr);
    DestroyMenu(menu);
    if (choice == 1 && SetForegroundWindow(previous)) transfer();
    if (choice == 2) invoke("restore", V());
    if (choice == 3) ShowWindow(root, SW_RESTORE);
    if (choice == 4) {
      keepRunning = false;
      PostMessageW(root, WM_CLOSE, 0, 0);
    }
    return true;
  }
  return false;
}
void StopNative() {
  if (!channel) return;
  if (install) {
    install(nullptr);
    install = nullptr;
  }
  while (!outputs.empty()) release(outputs.begin()->first);
  bars.clear();
  DragAcceptFiles(root, FALSE);
  UnregisterHotKey(root, 1);
  Shell_NotifyIconW(NIM_DELETE, &tray);
  channel->SetMethodCallHandler(nullptr);
  channel.reset();
  video::adapter.Reset();
  MFShutdown();
}
