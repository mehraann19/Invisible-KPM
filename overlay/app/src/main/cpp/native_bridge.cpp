#include <EGL/egl.h>
#include <GLES3/gl3.h>
#include <android/native_window_jni.h>
#include <arpa/inet.h>
#include <jni.h>
#include <netinet/in.h>
#include <sys/socket.h>
#include <unistd.h>

#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

#include "imgui.h"
#include "imgui_impl_opengl3.h"

namespace {

struct NpcBox {
    float sx;
    float sy;
    float head_sx;
    float head_sy;
    float dist;
    std::string name;
};

struct OverlayState {
    bool kpm_active = false;
    int target_pid = 0;
    int working_patches = 0;
    bool no_recoil = false;
    bool aimbot = false;
    int hs_rate = 70;
    bool esp_loc = false;
    bool esp_name = false;
    std::vector<NpcBox> npcs;
};

std::mutex g_state_mtx;
OverlayState g_state;

std::mutex g_cmd_mtx;
std::vector<std::string> g_pending_cmds;

struct TouchEvt {
    int action;
    float x;
    float y;
};

std::mutex g_touch_mtx;
std::vector<TouchEvt> g_touch_queue;

std::atomic<bool> g_running{false};
std::atomic<bool> g_menu_open{true};
std::atomic<bool> g_should_exit{false};
std::atomic<int> g_width{1080};
std::atomic<int> g_height{2400};
std::atomic<bool> g_surface_changed{false};

std::atomic<int> g_menu_x{40};
std::atomic<int> g_menu_y{120};
std::atomic<int> g_menu_w{500};
std::atomic<int> g_menu_h{380};

ANativeWindow* g_window = nullptr;
std::thread g_render_thread;
std::thread g_net_thread;

int connect_daemon() {
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    sockaddr_in addr{};
    addr.sin_family = AF_INET;
    addr.sin_port = htons(27015);
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    if (connect(fd, reinterpret_cast<sockaddr*>(&addr), sizeof(addr)) != 0) {
        close(fd);
        return -1;
    }
    return fd;
}

bool send_line(int fd, const std::string& s) {
    std::string msg = s + "\n";
    ssize_t sent = send(fd, msg.data(), msg.size(), 0);
    return sent == static_cast<ssize_t>(msg.size());
}

bool read_line(int fd, std::string& out) {
    out.clear();
    char ch = 0;
    while (true) {
        ssize_t n = recv(fd, &ch, 1, 0);
        if (n <= 0) return false;
        if (ch == '\n') break;
        if (ch != '\r') out.push_back(ch);
    }
    return true;
}

void queue_cmd(const std::string& cmd) {
    std::lock_guard<std::mutex> lk(g_cmd_mtx);
    g_pending_cmds.push_back(cmd);
}

void net_loop() {
    int fd = -1;
    int last_w = 0;
    int last_h = 0;
    while (g_running.load()) {
        if (fd < 0) {
            fd = connect_daemon();
            if (fd < 0) {
                usleep(250000);
                continue;
            }
            last_w = 0;
            last_h = 0;
        }

        int cur_w = g_width.load();
        int cur_h = g_height.load();
        if (cur_w != last_w || cur_h != last_h) {
            char buf[64];
            std::snprintf(buf, sizeof(buf), "SET screen %d %d", cur_w, cur_h);
            if (!send_line(fd, buf)) {
                close(fd);
                fd = -1;
                continue;
            }
            std::string ack;
            if (!read_line(fd, ack)) {
                close(fd);
                fd = -1;
                continue;
            }
            last_w = cur_w;
            last_h = cur_h;
        }

        std::vector<std::string> cmds;
        {
            std::lock_guard<std::mutex> lk(g_cmd_mtx);
            cmds.swap(g_pending_cmds);
        }
        bool ok = true;
        for (const auto& c : cmds) {
            if (!send_line(fd, c)) {
                ok = false;
                break;
            }
            std::string ack;
            if (!read_line(fd, ack)) {
                ok = false;
                break;
            }
            if (c == "EXIT") {
                g_running.store(false);
                break;
            }
        }
        if (!ok) {
            close(fd);
            fd = -1;
            continue;
        }
        if (!g_running.load()) break;

        if (!send_line(fd, "GET")) {
            close(fd);
            fd = -1;
            continue;
        }

        std::vector<NpcBox> parsed_npcs;
        bool kpm = false;
        int pid = 0;
        int patches = 0;
        std::string line;
        while (read_line(fd, line)) {
            if (line == "END") break;
            if (line.rfind("STATUS ", 0) == 0) {
                std::istringstream iss(line.substr(7));
                std::string tok;
                while (iss >> tok) {
                    if (tok.rfind("kpm=", 0) == 0) kpm = (tok.substr(4) == "1");
                    else if (tok.rfind("pid=", 0) == 0) pid = std::atoi(tok.substr(4).c_str());
                    else if (tok.rfind("patches=", 0) == 0) patches = std::atoi(tok.substr(8).c_str());
                    else if (tok.rfind("menu=", 0) == 0) g_menu_open.store(tok.substr(5) == "1");
                }
            } else if (line.rfind("NPC|", 0) == 0) {
                std::vector<std::string> parts;
                std::stringstream ss(line);
                std::string item;
                while (std::getline(ss, item, '|')) parts.push_back(item);
                if (parts.size() >= 7) {
                    NpcBox b;
                    b.sx = std::strtof(parts[1].c_str(), nullptr);
                    b.sy = std::strtof(parts[2].c_str(), nullptr);
                    b.head_sx = std::strtof(parts[4].c_str(), nullptr);
                    b.head_sy = std::strtof(parts[5].c_str(), nullptr);
                    b.dist = std::strtof(parts[3].c_str(), nullptr);
                    b.name = parts[6];
                    parsed_npcs.push_back(std::move(b));
                }
            }
        }
        {
            std::lock_guard<std::mutex> lk(g_state_mtx);
            g_state.kpm_active = kpm;
            g_state.target_pid = pid;
            g_state.working_patches = patches;
            g_state.npcs.swap(parsed_npcs);
        }
        usleep(33000);
    }
    if (fd >= 0) close(fd);
}

void draw_esp(ImDrawList* bg, const OverlayState& st) {
    if (!st.esp_loc && !st.esp_name) return;
    for (const auto& npc : st.npcs) {
        float h = npc.sy - npc.head_sy;
        if (h < 12.0f) h = 12.0f;
        float w = h * 0.55f;
        float x0 = npc.head_sx - w * 0.5f;
        float y0 = npc.head_sy;
        float x1 = npc.head_sx + w * 0.5f;
        float y1 = npc.head_sy + h;

        if (st.esp_loc) {
            bg->AddRect(ImVec2(x0, y0), ImVec2(x1, y1), IM_COL32(0, 230, 140, 230), 0.0f, 0, 2.0f);
            char dbuf[24];
            std::snprintf(dbuf, sizeof(dbuf), "%.0fm", npc.dist);
            bg->AddText(ImVec2(x0, y1 + 2.0f), IM_COL32(255, 255, 255, 240), dbuf);
        }
        if (st.esp_name && !npc.name.empty()) {
            bg->AddText(ImVec2(x0, y0 - 18.0f), IM_COL32(255, 220, 80, 255), npc.name.c_str());
        }
    }
}

void apply_style() {
    ImGuiStyle& st = ImGui::GetStyle();
    st.WindowRounding = 6.0f;
    st.ChildRounding = 4.0f;
    st.FrameRounding = 4.0f;
    st.GrabRounding = 4.0f;
    st.TabRounding = 4.0f;
    st.WindowBorderSize = 1.0f;
    st.FrameBorderSize = 1.0f;
    st.WindowPadding = ImVec2(14.0f, 12.0f);
    st.FramePadding = ImVec2(8.0f, 5.0f);
    st.ItemSpacing = ImVec2(8.0f, 8.0f);

    ImVec4* c = st.Colors;
    c[ImGuiCol_WindowBg] = ImVec4(0.07f, 0.08f, 0.10f, 0.94f);
    c[ImGuiCol_ChildBg] = ImVec4(0.09f, 0.10f, 0.13f, 0.90f);
    c[ImGuiCol_Border] = ImVec4(0.20f, 0.23f, 0.30f, 0.85f);
    c[ImGuiCol_FrameBg] = ImVec4(0.12f, 0.14f, 0.18f, 1.00f);
    c[ImGuiCol_FrameBgHovered] = ImVec4(0.17f, 0.20f, 0.26f, 1.00f);
    c[ImGuiCol_FrameBgActive] = ImVec4(0.22f, 0.26f, 0.34f, 1.00f);
    c[ImGuiCol_TitleBg] = ImVec4(0.07f, 0.08f, 0.10f, 1.00f);
    c[ImGuiCol_TitleBgActive] = ImVec4(0.09f, 0.10f, 0.13f, 1.00f);
    c[ImGuiCol_CheckMark] = ImVec4(0.24f, 0.52f, 0.96f, 1.00f);
    c[ImGuiCol_SliderGrab] = ImVec4(0.24f, 0.52f, 0.96f, 1.00f);
    c[ImGuiCol_SliderGrabActive] = ImVec4(0.36f, 0.62f, 1.00f, 1.00f);
    c[ImGuiCol_Button] = ImVec4(0.14f, 0.17f, 0.23f, 1.00f);
    c[ImGuiCol_ButtonHovered] = ImVec4(0.20f, 0.25f, 0.34f, 1.00f);
    c[ImGuiCol_ButtonActive] = ImVec4(0.24f, 0.52f, 0.96f, 1.00f);
    c[ImGuiCol_Tab] = ImVec4(0.10f, 0.12f, 0.16f, 1.00f);
    c[ImGuiCol_TabHovered] = ImVec4(0.18f, 0.22f, 0.30f, 1.00f);
    c[ImGuiCol_TabSelected] = ImVec4(0.24f, 0.52f, 0.96f, 0.85f);
    c[ImGuiCol_Text] = ImVec4(0.92f, 0.94f, 0.97f, 1.00f);
}

void render_loop() {
    EGLDisplay dpy = eglGetDisplay(EGL_DEFAULT_DISPLAY);
    eglInitialize(dpy, nullptr, nullptr);

    const EGLint cfg_attrs[] = {
        EGL_RENDERABLE_TYPE, EGL_OPENGL_ES3_BIT,
        EGL_SURFACE_TYPE, EGL_WINDOW_BIT,
        EGL_RED_SIZE, 8,
        EGL_GREEN_SIZE, 8,
        EGL_BLUE_SIZE, 8,
        EGL_ALPHA_SIZE, 8,
        EGL_NONE
    };
    EGLConfig cfg = nullptr;
    EGLint num_cfg = 0;
    eglChooseConfig(dpy, cfg_attrs, &cfg, 1, &num_cfg);

    const EGLint ctx_attrs[] = {EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE};
    EGLContext ctx = eglCreateContext(dpy, cfg, EGL_NO_CONTEXT, ctx_attrs);
    EGLSurface surf = eglCreateWindowSurface(dpy, cfg, g_window, nullptr);
    eglMakeCurrent(dpy, surf, surf, ctx);

    IMGUI_CHECKVERSION();
    ImGui::CreateContext();
    ImGuiIO& io = ImGui::GetIO();
    io.IniFilename = nullptr;
    apply_style();
    ImGui::GetStyle().ScaleAllSizes(1.45f);
    io.FontGlobalScale = 1.65f;
    ImGui_ImplOpenGL3_Init("#version 300 es");

    while (g_running.load()) {
        int w = g_width.load();
        int h = g_height.load();
        if (g_surface_changed.exchange(false)) {
            glViewport(0, 0, w, h);
        }

        io.DisplaySize = ImVec2(static_cast<float>(w), static_cast<float>(h));
        io.DeltaTime = 1.0f / 60.0f;
        {
            std::lock_guard<std::mutex> lk(g_touch_mtx);
            while (!g_touch_queue.empty()) {
                TouchEvt ev = g_touch_queue.front();
                g_touch_queue.erase(g_touch_queue.begin());
                io.AddMouseSourceEvent(ImGuiMouseSource_TouchScreen);
                io.AddMousePosEvent(ev.x, ev.y);
                if (ev.action == 0) {
                    io.AddMouseButtonEvent(0, true);
                    break;
                } else if (ev.action == 1 || ev.action == 3) {
                    io.AddMouseButtonEvent(0, false);
                    break;
                }
            }
        }

        ImGui_ImplOpenGL3_NewFrame();
        ImGui::NewFrame();

        OverlayState snapshot;
        {
            std::lock_guard<std::mutex> lk(g_state_mtx);
            snapshot = g_state;
        }

        draw_esp(ImGui::GetBackgroundDrawList(), snapshot);

        if (g_menu_open.load()) {
            ImGui::SetNextWindowPos(ImVec2(40.0f, 120.0f), ImGuiCond_FirstUseEver);
            ImGui::SetNextWindowSize(ImVec2(500.0f, 380.0f), ImGuiCond_FirstUseEver);
            if (ImGui::Begin("INVISIBLEX", nullptr, ImGuiWindowFlags_NoCollapse | ImGuiWindowFlags_NoResize)) {
                ImVec2 wp = ImGui::GetWindowPos();
                ImVec2 ws = ImGui::GetWindowSize();
                g_menu_x.store(static_cast<int>(wp.x));
                g_menu_y.store(static_cast<int>(wp.y));
                g_menu_w.store(static_cast<int>(ws.x));
                g_menu_h.store(static_cast<int>(ws.y));
                if (ImGui::BeginTabBar("MainTabs")) {
                    if (ImGui::BeginTabItem("Aimbot")) {
                        static bool s_aimbot = false;
                        static bool s_no_recoil = false;
                        static int s_hs_rate = 70;
                        ImGui::Spacing();
                        if (ImGui::Checkbox("Aimbot (On Firing)", &s_aimbot)) {
                            queue_cmd(s_aimbot ? "SET aimbot 1" : "SET aimbot 0");
                        }
                        if (ImGui::Checkbox("No Recoil", &s_no_recoil)) {
                            queue_cmd(s_no_recoil ? "SET no_recoil 1" : "SET no_recoil 0");
                        }
                        ImGui::Spacing();
                        ImGui::SetNextItemWidth(-1.0f);
                        if (ImGui::SliderInt("Headshot Rate", &s_hs_rate, 0, 100, "%d%%")) {
                            char buf[32];
                            std::snprintf(buf, sizeof(buf), "SET hs_rate %d", s_hs_rate);
                            queue_cmd(buf);
                        }
                        ImGui::EndTabItem();
                    }

                    if (ImGui::BeginTabItem("NPC")) {
                        static bool s_loc = false;
                        static bool s_name = false;
                        ImGui::Spacing();
                        if (ImGui::Checkbox("Player Location", &s_loc)) {
                            std::lock_guard<std::mutex> lk(g_state_mtx);
                            g_state.esp_loc = s_loc;
                            queue_cmd(s_loc ? "SET esp_loc 1" : "SET esp_loc 0");
                        }
                        if (ImGui::Checkbox("Player Name", &s_name)) {
                            std::lock_guard<std::mutex> lk(g_state_mtx);
                            g_state.esp_name = s_name;
                            queue_cmd(s_name ? "SET esp_name 1" : "SET esp_name 0");
                        }
                        ImGui::EndTabItem();
                    }

                    if (ImGui::BeginTabItem("Settings")) {
                        ImGui::Spacing();
                        ImGui::Text("KPM:");
                        ImGui::SameLine();
                        ImGui::TextColored(
                            snapshot.kpm_active ? ImVec4(0.25f, 0.85f, 0.45f, 1.0f) : ImVec4(0.95f, 0.35f, 0.35f, 1.0f),
                            "%s", snapshot.kpm_active ? "Active" : "Inactive"
                        );
                        ImGui::Text("Target PID: %d", snapshot.target_pid);
                        ImGui::Text("Patch Status: %s", snapshot.working_patches > 0 ? "Active" : "Inactive");
                        ImGui::Text("Working Patches: %d", snapshot.working_patches);
                        ImGui::TextDisabled("Toggle Key: Volume Up");
                        ImGui::Spacing();
                        ImGui::Separator();
                        ImGui::Spacing();
                        if (ImGui::Button("Close", ImVec2(140.0f, 44.0f))) {
                            queue_cmd("SET menu 0");
                            g_menu_open.store(false);
                        }
                        ImGui::SameLine();
                        if (ImGui::Button("Exit", ImVec2(140.0f, 44.0f))) {
                            queue_cmd("EXIT");
                            g_should_exit.store(true);
                            g_menu_open.store(false);
                        }
                        ImGui::EndTabItem();
                    }
                    ImGui::EndTabBar();
                }
            }
            ImGui::End();
        }

        ImGui::Render();
        glViewport(0, 0, w, h);
        glClearColor(0.0f, 0.0f, 0.0f, 0.0f);
        glClear(GL_COLOR_BUFFER_BIT);
        ImGui_ImplOpenGL3_RenderDrawData(ImGui::GetDrawData());
        eglSwapBuffers(dpy, surf);
    }

    ImGui_ImplOpenGL3_Shutdown();
    ImGui::DestroyContext();
    eglMakeCurrent(dpy, EGL_NO_SURFACE, EGL_NO_SURFACE, EGL_NO_CONTEXT);
    eglDestroySurface(dpy, surf);
    eglDestroyContext(dpy, ctx);
    eglTerminate(dpy);
}

}  // namespace

extern "C" JNIEXPORT void JNICALL
Java_com_invisiblex_overlay_OverlayService_nativeSurfaceCreated(
    JNIEnv* env, jobject, jobject surface, jint width, jint height) {
    if (g_running.load()) return;
    g_window = ANativeWindow_fromSurface(env, surface);
    g_width.store(width > 0 ? width : 1080);
    g_height.store(height > 0 ? height : 2400);
    g_should_exit.store(false);
    g_running.store(true);
    g_net_thread = std::thread(net_loop);
    g_render_thread = std::thread(render_loop);
}

extern "C" JNIEXPORT void JNICALL
Java_com_invisiblex_overlay_OverlayService_nativeSurfaceChanged(
    JNIEnv*, jobject, jint width, jint height) {
    if (width > 0 && height > 0) {
        g_width.store(width);
        g_height.store(height);
        g_surface_changed.store(true);
    }
}

extern "C" JNIEXPORT void JNICALL
Java_com_invisiblex_overlay_OverlayService_nativeSurfaceDestroyed(JNIEnv*, jobject) {
    g_running.store(false);
    if (g_render_thread.joinable()) g_render_thread.join();
    if (g_net_thread.joinable()) g_net_thread.join();
    if (g_window) {
        ANativeWindow_release(g_window);
        g_window = nullptr;
    }
}

extern "C" JNIEXPORT void JNICALL
Java_com_invisiblex_overlay_OverlayService_nativeOnTouch(
    JNIEnv*, jobject, jint action, jfloat x, jfloat y) {
    std::lock_guard<std::mutex> lk(g_touch_mtx);
    g_touch_queue.push_back(TouchEvt{action, x, y});
}

extern "C" JNIEXPORT void JNICALL
Java_com_invisiblex_overlay_OverlayService_nativeSetMenuOpen(JNIEnv*, jobject, jboolean open) {
    g_menu_open.store(open == JNI_TRUE);
}

extern "C" JNIEXPORT jboolean JNICALL
Java_com_invisiblex_overlay_OverlayService_nativeIsMenuOpen(JNIEnv*, jobject) {
    return g_menu_open.load() ? JNI_TRUE : JNI_FALSE;
}

extern "C" JNIEXPORT jboolean JNICALL
Java_com_invisiblex_overlay_OverlayService_nativeShouldExit(JNIEnv*, jobject) {
    return g_should_exit.load() ? JNI_TRUE : JNI_FALSE;
}

extern "C" JNIEXPORT void JNICALL
Java_com_invisiblex_overlay_OverlayService_nativeGetMenuBounds(JNIEnv* env, jobject, jintArray out) {
    jint vals[4] = {g_menu_x.load(), g_menu_y.load(), g_menu_w.load(), g_menu_h.load()};
    env->SetIntArrayRegion(out, 0, 4, vals);
}
