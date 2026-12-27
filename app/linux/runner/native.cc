#include <flutter_linux/flutter_linux.h>
#include <gtk/gtk.h>
#include <epoxy/gl.h>
#include <gdk/gdkx.h>
#include <dlfcn.h>
#include <memory>
#include <mutex>
#include <map>
#include <vector>
#include <algorithm>
#include "../../native/texture.h"
#ifdef WD_VAAPI
#include "dmabuf.h"
#endif

namespace {
FlTextureRegistrar* registry;
FlMethodChannel* channel;
Install install;
std::mutex guard;
struct Frame {
  uint32_t width = 0, height = 0;
  std::vector<uint8_t> pixels;
#ifdef WD_VAAPI
  std::shared_ptr<DmaFrame> dma;
#endif
};
struct Output {
  std::mutex lock;
  std::shared_ptr<Frame> latest;
  GLuint texture = 0;
  GtkWidget* window = nullptr;
  bool software = false;
#ifdef WD_VAAPI
  std::unique_ptr<VaDecoder> decoder;
  std::shared_ptr<DmaFrame> current;
#endif
};
struct WdTexture {
  FlTextureGL parent;
  Output* out;
};
struct WdTextureClass {
  FlTextureGLClass parent;
};
G_DEFINE_TYPE(WdTexture, wd_texture, fl_texture_gl_get_type())
std::map<std::string, WdTexture*> streams;
// Retire names on the next render callback with Flutter's GL context current.
std::mutex retired_lock;
std::vector<GLuint> retired;
gboolean populate(FlTextureGL* self, uint32_t* target, uint32_t* name,
                  uint32_t* width, uint32_t* height, GError**) {
  auto& out = *reinterpret_cast<WdTexture*>(self)->out;
  std::shared_ptr<Frame> frame;
  {
    std::lock_guard<std::mutex> l(out.lock);
    frame = out.latest;
  }
  if (!frame) return FALSE;
  {
    std::lock_guard<std::mutex> l(retired_lock);
    if (!retired.empty()) {
      glDeleteTextures(retired.size(), retired.data());
      retired.clear();
    }
  }
  if (!out.texture) glGenTextures(1, &out.texture);
  GLint old = 0;
  glGetIntegerv(GL_TEXTURE_BINDING_2D, &old);
  glBindTexture(GL_TEXTURE_2D, out.texture);
  glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
  glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
#ifdef WD_VAAPI
  if (frame->dma) {
    if (!frame->dma->import(out.texture)) {
      std::lock_guard<std::mutex> l(out.lock);
      out.software = true;
      glBindTexture(GL_TEXTURE_2D, old);
      return FALSE;
    }
    out.current = frame->dma;
  } else
#endif
  {
    glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, frame->width, frame->height, 0,
                 GL_BGRA, GL_UNSIGNED_BYTE, frame->pixels.data());
  }
  glBindTexture(GL_TEXTURE_2D, old);
  *target = GL_TEXTURE_2D;
  *name = out.texture;
  *width = frame->width;
  *height = frame->height;
  return TRUE;
}
void wd_texture_class_init(WdTextureClass* cls) {
  FL_TEXTURE_GL_CLASS(cls)->populate = populate;
  G_OBJECT_CLASS(cls)->finalize = [](GObject* object) {
    auto out = reinterpret_cast<WdTexture*>(object)->out;
    if (out->texture) {
      std::lock_guard<std::mutex> l(retired_lock);
      retired.push_back(out->texture);
    }
    delete out;
    G_OBJECT_CLASS(wd_texture_parent_class)->finalize(object);
  };
}
void wd_texture_init(WdTexture* texture) { texture->out = new Output(); }
int64_t submit(const uint8_t* id, uint32_t kind, uint32_t width,
               uint32_t height, const uint8_t* data, size_t length) {
  WdTexture* texture;
  {
    std::lock_guard<std::mutex> l(guard);
    auto it = streams.find(SessionKey(id));
    if (it == streams.end()) return -1;
    texture = it->second;
    g_object_ref(texture);
  }
  g_autoptr(FlTexture) ref = FL_TEXTURE(texture);
  auto& out = *texture->out;
  auto frame = std::make_shared<Frame>();
  frame->width = width;
  frame->height = height;
  if (kind == 0) {
    if (length != size_t(width) * height * 4) return -1;
    frame->pixels.assign(data, data + length);
  } else {
#ifdef WD_VAAPI
    {
      std::lock_guard<std::mutex> l(out.lock);
      if (out.software || out.window) return -1;
    }
    if (!out.decoder) {
      out.decoder.reset(new VaDecoder());
      if (!out.decoder->start(kind)) {
        std::lock_guard<std::mutex> l(out.lock);
        out.software = true;
        return -1;
      }
    }
    frame->dma = out.decoder->decode(data, length);
    if (!frame->dma) return -1;
#else
    return -1;
#endif
  }
  {
    std::lock_guard<std::mutex> l(out.lock);
    out.latest = frame;
  }
  return fl_texture_registrar_mark_texture_frame_available(registry, ref)
             ? fl_texture_get_id(ref)
             : -1;
}
void release(WdTexture* texture) {
  auto& out = *texture->out;
  if (out.window) gtk_widget_destroy(out.window);
  fl_texture_registrar_unregister_texture(registry, FL_TEXTURE(texture));
  g_object_unref(texture);
}
void popup(Output* out) {
  std::lock_guard<std::mutex> l(out->lock);
  if (out->window) {
    gtk_window_present(GTK_WINDOW(out->window));
    return;
  }
  auto win = out->window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
  gtk_window_set_title(GTK_WINDOW(win), "World Desktop");
  gtk_window_set_default_size(GTK_WINDOW(win), 960, 540);
  g_signal_connect(win, "destroy", G_CALLBACK(+[](GtkWidget*, Output* o) {
                     std::lock_guard<std::mutex> lock(o->lock);
                     o->window = nullptr;
                   }),
                   out);
  g_signal_connect(
      win, "draw",
      G_CALLBACK(+[](GtkWidget* widget, cairo_t* cr, Output* o) -> gboolean {
        std::shared_ptr<Frame> f;
        {
          std::lock_guard<std::mutex> lock(o->lock);
          f = o->latest;
        }
        if (!f || f->pixels.empty()) return FALSE;
        auto surface = cairo_image_surface_create_for_data(
            f->pixels.data(), CAIRO_FORMAT_RGB24, f->width, f->height,
            f->width * 4);
        cairo_scale(
            cr, double(gtk_widget_get_allocated_width(widget)) / f->width,
            double(gtk_widget_get_allocated_height(widget)) / f->height);
        cairo_set_source_surface(cr, surface, 0, 0);
        cairo_paint(cr);
        cairo_surface_destroy(surface);
        return TRUE;
      }),
      out);
  gtk_widget_add_tick_callback(
      win,
      [](GtkWidget* w, GdkFrameClock*, gpointer) -> gboolean {
        gtk_widget_queue_draw(w);
        return TRUE;
      },
      nullptr, nullptr);
  gtk_widget_show_all(win);
}
struct Dot {
  double x, y;
  gint64 start, ttl;
  bool pointer;
};
struct Ink {
  GtkWidget* layer = nullptr;
  GdkWindow* target = nullptr;
  std::vector<Dot> dots;
  guint timer = 0;
  ~Ink() {
    if (timer) g_source_remove(timer);
    if (layer) gtk_widget_destroy(layer);
    g_clear_object(&target);
  }
  static gboolean draw(GtkWidget* widget, cairo_t* cr, Ink* ink) {
    cairo_set_operator(cr, CAIRO_OPERATOR_SOURCE);
    cairo_set_source_rgba(cr, 0, 0, 0, 0);
    cairo_paint(cr);
    cairo_set_operator(cr, CAIRO_OPERATOR_OVER);
    for (const auto& dot : ink->dots) {
      auto a = 1. - double(g_get_monotonic_time() - dot.start) / dot.ttl;
      if (dot.pointer)
        cairo_set_source_rgba(cr, 1., .22, .28, a);
      else
        cairo_set_source_rgba(cr, .25, 1., .7, a);
      cairo_arc(cr, dot.x * gtk_widget_get_allocated_width(widget),
                dot.y * gtk_widget_get_allocated_height(widget),
                dot.pointer ? 8 : 4, 0, 2 * G_PI);
      cairo_fill(cr);
    }
    return TRUE;
  }
  static gboolean tick(gpointer data) {
    auto ink = static_cast<Ink*>(data);
    auto& dots = ink->dots;
    dots.erase(std::remove_if(dots.begin(), dots.end(),
                              [](const Dot& p) {
                                return g_get_monotonic_time() - p.start >=
                                       p.ttl;
                              }),
               dots.end());
    if (dots.empty() || !gdk_window_is_visible(ink->target) ||
        gdk_window_is_destroyed(ink->target)) {
      gtk_widget_hide(ink->layer);
      ink->timer = 0;
      return G_SOURCE_REMOVE;
    }
    int x, y;
    gdk_window_get_origin(ink->target, &x, &y);
    gtk_window_move(GTK_WINDOW(ink->layer), x, y);
    gtk_window_resize(GTK_WINDOW(ink->layer), gdk_window_get_width(ink->target),
                      gdk_window_get_height(ink->target));
    gtk_widget_show(ink->layer);
    gtk_widget_queue_draw(ink->layer);
    return G_SOURCE_CONTINUE;
  }
  void add(Dot dot) {
    if (!target) return;
    if (!layer) {
      auto visual = gdk_screen_get_rgba_visual(gdk_screen_get_default());
      if (!visual || !gdk_screen_is_composited(gdk_screen_get_default()))
        return;
      layer = gtk_window_new(GTK_WINDOW_POPUP);
      gtk_widget_set_visual(layer, visual);
      gtk_widget_set_app_paintable(layer, TRUE);
      gtk_window_set_keep_above(GTK_WINDOW(layer), TRUE);
      gtk_window_set_accept_focus(GTK_WINDOW(layer), FALSE);
      gtk_widget_realize(layer);
      gdk_window_set_pass_through(gtk_widget_get_window(layer), TRUE);
      g_signal_connect(layer, "draw", G_CALLBACK(draw), this);
    }
    if (dot.pointer)
      dots.erase(std::remove_if(dots.begin(), dots.end(),
                                [](const Dot& p) { return p.pointer; }),
                 dots.end());
    if (dots.size() >= 256) dots.erase(dots.begin());
    dots.push_back(dot);
    if (!timer) timer = g_timeout_add(16, tick, this);
  }
};
std::map<std::string, std::unique_ptr<Ink>> inks;
std::vector<GtkWidget*> panels;
GtkStatusIcon* tray = nullptr;
int key = 0;
void send(const char* method, FlValue* value) {
  fl_method_channel_invoke_method(channel, method, value, nullptr, nullptr,
                                  nullptr);
  fl_value_unref(value);
}
void receive_files(GtkWidget*, GdkDragContext*, gint, gint,
                   GtkSelectionData* data, guint, guint, gpointer) {
  g_auto(GStrv) uris = gtk_selection_data_get_uris(data);
  if (!channel || !uris) return;
  auto list = fl_value_new_list();
  for (size_t i = 0; uris[i] && i < 17; ++i) {
    g_autofree gchar* host = nullptr;
    g_autofree gchar* path = g_filename_from_uri(uris[i], &host, nullptr);
    if (!path || (host && *host && g_strcmp0(host, "localhost") != 0) ||
        !g_utf8_validate(path, -1, nullptr)) {
      fl_value_unref(list);
      return;
    }
    fl_value_append_take(list, fl_value_new_string(path));
  }
  send("drop", list);
}
void clear() {
  for (auto win : panels) gtk_widget_destroy(win);
  panels.clear();
  inks.clear();
}
FlValue* get(FlValue* row, const char* k) {
  return fl_value_lookup_string(row, k);
}
const char* text(FlValue* row, const char* k) {
  return fl_value_get_string(get(row, k));
}
bool flag(FlValue* row, const char* k) {
  return fl_value_get_bool(get(row, k));
}
void indicators(FlValue* rows) {
  clear();
  for (size_t i = 0; i < fl_value_get_length(rows); i++) {
    auto row = fl_value_get_list_value(rows, i);
    auto display = gdk_display_get_default();
    auto xid = fl_value_get_int(get(row, "window"));
    if (xid > 0 && GDK_IS_X11_DISPLAY(display)) {
      auto ink = std::make_unique<Ink>();
      ink->target = gdk_x11_window_foreign_new_for_display(display, xid);
      inks[text(row, "id")] = std::move(ink);
    }
    GtkWidget* win = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    panels.push_back(win);
    gtk_window_set_keep_above(GTK_WINDOW(win), TRUE);
    gtk_window_set_decorated(GTK_WINDOW(win), FALSE);
    gtk_window_set_skip_taskbar_hint(GTK_WINDOW(win), TRUE);
    gtk_window_set_accept_focus(GTK_WINDOW(win), FALSE);
    gtk_window_set_deletable(GTK_WINDOW(win), FALSE);
    gtk_window_move(GTK_WINDOW(win), 14, 14 + 52 * i);
    auto box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 8);
    gtk_container_set_border_width(GTK_CONTAINER(box), 6);
    gtk_container_add(GTK_CONTAINER(win), box);
    gtk_container_add(GTK_CONTAINER(box), gtk_image_new_from_icon_name(
        "world-desktop", GTK_ICON_SIZE_LARGE_TOOLBAR));
    std::string label = flag(row, "paused") ? "Пауза  " : "";
    auto name = gtk_label_new((label + text(row, "title")).c_str());
    gtk_label_set_max_width_chars(GTK_LABEL(name), 38);
    gtk_label_set_ellipsize(GTK_LABEL(name), PANGO_ELLIPSIZE_END);
    gtk_container_add(GTK_CONTAINER(box), name);
    for (bool mic : {true, false}) {
      bool blocked = flag(row, mic ? "micBlocked" : "audioBlocked");
      bool active = flag(row, mic ? "mic" : "listening");
      auto btn = gtk_button_new_with_label(
          mic ? (blocked ? "MIC ×" : active ? "MIC ON" : "MIC OFF")
              : (blocked ? "Звук ×" : active ? "Звук ВКЛ" : "Звук —"));
      gtk_widget_set_tooltip_text(btn, blocked ? "Разрешить" : "Заглушить");
      gtk_widget_set_sensitive(btn, !flag(row, "paused"));
      g_object_set_data_full(G_OBJECT(btn), "session", g_strdup(text(row, "id")), g_free);
      g_signal_connect(btn, "clicked", G_CALLBACK(+[](GtkButton* b, gpointer is_mic) {
        auto id = static_cast<char*>(g_object_get_data(G_OBJECT(b), "session"));
        send(is_mic ? "muteMic" : "muteAudio", fl_value_new_string(id));
      }), GINT_TO_POINTER(mic));
      gtk_container_add(GTK_CONTAINER(box), btn);
    }
    for (bool kill : {false, true}) {
      auto btn = gtk_button_new_with_label(kill                   ? "Стоп всем"
                                           : flag(row, "control") ? "Отозвать"
                                                                  : "Просмотр");
      gtk_widget_set_sensitive(btn, kill || flag(row, "control"));
      if (kill)
        gtk_style_context_add_class(gtk_widget_get_style_context(btn),
                                    "destructive-action");
      g_object_set_data_full(G_OBJECT(btn), "session",
                             g_strdup(text(row, "id")), g_free);
      g_signal_connect(
          btn, "clicked", G_CALLBACK(+[](GtkButton* b, gpointer stop) {
            auto id =
                static_cast<char*>(g_object_get_data(G_OBJECT(b), "session"));
            send(stop ? "killAll" : "pause", fl_value_new_string(id));
          }),
          GINT_TO_POINTER(kill));
      gtk_container_add(GTK_CONTAINER(box), btn);
    }
    if (flag(row, "swap")) {
      auto btn = gtk_button_new_with_label("P1 ↔ P2");
      g_signal_connect(btn, "clicked", G_CALLBACK(+[](GtkButton*, gpointer) {
                         send("swap", fl_value_new_null());
                       }),
                       nullptr);
      gtk_container_add(GTK_CONTAINER(box), btn);
    }
    gtk_widget_show_all(win);
  }
}
GdkFilterReturn filter(GdkXEvent* event, GdkEvent*, gpointer) {
  auto x = static_cast<XEvent*>(event);
  if (x->type == KeyPress && key && int(x->xkey.keycode) == key &&
      (x->xkey.state & (ControlMask | Mod1Mask)) == (ControlMask | Mod1Mask)) {
    send("transfer", fl_value_new_int(0));
    return GDK_FILTER_REMOVE;
  }
  return GDK_FILTER_CONTINUE;
}
bool hotkey(const char* shortcut) {
  auto display = gdk_display_get_default();
  if (!GDK_IS_X11_DISPLAY(display)) return false;
  auto d = GDK_DISPLAY_XDISPLAY(display);
  if (key) XUngrabKey(d, key, ControlMask | Mod1Mask, DefaultRootWindow(d));
  key = 0;
  if (!shortcut) return true;
  int candidate = XKeysymToKeycode(d, XStringToKeysym(shortcut));
  if (!candidate) return false;
  gdk_x11_display_error_trap_push(display);
  XGrabKey(d, candidate, ControlMask | Mod1Mask, DefaultRootWindow(d), False,
           GrabModeAsync, GrabModeAsync);
  if (gdk_x11_display_error_trap_pop(display)) return false;
  key = candidate;
  return true;
}
void method(FlMethodChannel*, FlMethodCall* call, gpointer) {
  auto args = fl_method_call_get_args(call);
  std::string action = fl_method_call_get_name(call);
  g_autoptr(FlValue) result = nullptr;
  const char* error = nullptr;
  if (action == "attach") {
    if (!install) {
      auto lib = dlopen("libwd_ffi.so", RTLD_NOLOAD | RTLD_NOW);
      if (!lib) {
        auto path = g_getenv("WD_FFI_LIBRARY");
        if (path) lib = dlopen(path, RTLD_NOLOAD | RTLD_NOW);
      }
      if (lib) {
        install = reinterpret_cast<Install>(dlsym(lib, "wd_texture_submit"));
        dlclose(lib);
      }
      if (install) install(submit);
    }
    auto t = reinterpret_cast<WdTexture*>(
        g_object_new(wd_texture_get_type(), nullptr));
    if (!install ||
        !fl_texture_registrar_register_texture(registry, FL_TEXTURE(t))) {
      g_object_unref(t);
      error = "OpenGL texture registration failed";
    } else {
      std::lock_guard<std::mutex> l(guard);
      streams.emplace(text(args, "id"), t);
      result = fl_value_new_string("OpenGL");
    }
  } else if (action == "detach" || action == "popout") {
    std::lock_guard<std::mutex> l(guard);
    auto it = streams.find(fl_value_get_string(args));
    if (it != streams.end()) {
      if (action == "popout")
        popup(it->second->out);
      else {
        release(it->second);
        streams.erase(it);
      }
    }
  } else if (action == "indicators")
    indicators(args);
  else if (action == "hotkey") {
    if (!hotkey(fl_value_get_string(args)))
      error =
          "Глобальная клавиша недоступна. Настройте сочетание в композиторе.";
  } else if (action == "mark") {
    auto it = inks.find(text(args, "id"));
    if (it != inks.end()) {
      auto point = get(args, "Pointer");
      bool laser = point != nullptr;
      if (!point) point = get(args, "Mark");
      if (point)
        it->second->add(
            {fl_value_get_float(get(point, "x")),
             fl_value_get_float(get(point, "y")), g_get_monotonic_time(),
             laser ? 400000 : 1000 * fl_value_get_int(get(point, "ttl_ms")),
             laser});
    }
  } else if (action == "windows") {
    result = fl_value_new_list();
    if (GDK_IS_X11_DISPLAY(gdk_display_get_default())) {
      auto stack = gdk_screen_get_window_stack(gdk_screen_get_default());
      for (auto node = stack; node; node = node->next) {
        auto window = GDK_WINDOW(node->data);
        auto display = GDK_DISPLAY_XDISPLAY(gdk_display_get_default());
        char* name = nullptr;
        auto xid = gdk_x11_window_get_xid(window);
        gdk_x11_display_error_trap_push(gdk_display_get_default());
        XFetchName(display, xid, &name);
        gdk_x11_display_error_trap_pop_ignored(gdk_display_get_default());
        if (name && *name) {
          auto item = fl_value_new_list();
          auto safe = g_utf8_make_valid(name, -1);
          fl_value_append_take(item, fl_value_new_int(xid));
          fl_value_append_take(item, fl_value_new_string(safe));
          fl_value_append_take(result, item);
          g_free(safe);
        }
        if (name) XFree(name);
      }
      g_list_free_full(stack, g_object_unref);
    }
  } else {
    fl_method_call_respond_not_implemented(call, nullptr);
    return;
  }
  if (error)
    fl_method_call_respond_error(call, "native", error, nullptr, nullptr);
  else
    fl_method_call_respond_success(call, result, nullptr);
}
}  // namespace

void start_native(FlView* view) {
  auto engine = fl_view_get_engine(view);
  registry = fl_engine_get_texture_registrar(engine);
  g_object_ref(registry);
  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  channel =
      fl_method_channel_new(fl_engine_get_binary_messenger(engine),
                            "world.desktop/native", FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(channel, method, nullptr, nullptr);
  gtk_drag_dest_set(GTK_WIDGET(view), GTK_DEST_DEFAULT_ALL, nullptr, 0,
                    GDK_ACTION_COPY);
  gtk_drag_dest_add_uri_targets(GTK_WIDGET(view));
  g_signal_connect(view, "drag-data-received", G_CALLBACK(receive_files),
                   nullptr);
  gdk_window_add_filter(nullptr, filter, nullptr);
  tray = gtk_status_icon_new_from_icon_name("world-desktop");
  gtk_status_icon_set_tooltip_text(
      tray, "World Desktop • отправить окно / ПКМ для возврата");
  g_signal_connect(tray, "activate", G_CALLBACK(+[](GtkStatusIcon*, gpointer) {
                     send("transfer", fl_value_new_int(0));
                   }),
                   nullptr);
  g_signal_connect(tray, "popup-menu",
                   G_CALLBACK(+[](GtkStatusIcon*, guint, guint, gpointer) {
                     send("restore", fl_value_new_null());
                   }),
                   nullptr);
}
void stop_native() {
  if (!channel) return;
  if (install) {
    install(nullptr);
    install = nullptr;
  }
  hotkey(nullptr);
  gdk_window_remove_filter(nullptr, filter, nullptr);
  clear();
  for (auto& p : streams) release(p.second);
  streams.clear();
  fl_method_channel_set_method_call_handler(channel, nullptr, nullptr, nullptr);
  g_clear_object(&channel);
  g_clear_object(&tray);
  g_clear_object(&registry);
}
