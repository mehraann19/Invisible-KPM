cmake_minimum_required(VERSION 3.22.1)
project(invisiblex_overlay LANGUAGES CXX)

set(IMGUI_DIR ${CMAKE_CURRENT_SOURCE_DIR}/imgui)

add_library(invisiblex_overlay SHARED
    native_bridge.cpp
    ${IMGUI_DIR}/imgui.cpp
    ${IMGUI_DIR}/imgui_draw.cpp
    ${IMGUI_DIR}/imgui_tables.cpp
    ${IMGUI_DIR}/imgui_widgets.cpp
    ${IMGUI_DIR}/backends/imgui_impl_opengl3.cpp
)

target_include_directories(invisiblex_overlay PRIVATE
    ${IMGUI_DIR}
    ${IMGUI_DIR}/backends
)

target_compile_definitions(invisiblex_overlay PRIVATE
    IMGUI_IMPL_OPENGL_ES3
)

target_link_libraries(invisiblex_overlay
    android
    EGL
    GLESv3
    log
)
