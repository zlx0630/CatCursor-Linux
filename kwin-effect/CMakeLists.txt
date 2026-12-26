cmake_minimum_required(VERSION 3.21)
project(catcursor-kwin-effect LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

# KWin source tree matching the running KWin (see build.sh). KWin ships no
# development headers on Arch, so the plugin is compiled against the matching
# upstream source and links the installed libkwin.so.
set(KWIN_SRC "" CACHE PATH "Path to the KWin source tree of the running version")
if(NOT KWIN_SRC OR NOT EXISTS "${KWIN_SRC}/src/effect/effect.h")
    message(FATAL_ERROR "Set -DKWIN_SRC=<path to kwin-<version> source tree>")
endif()

execute_process(COMMAND kwin_wayland --version OUTPUT_VARIABLE _kwv OUTPUT_STRIP_TRAILING_WHITESPACE)
string(REGEX REPLACE "^kwin " "" KWIN_VERSION "${_kwv}")
string(REPLACE "." ";" _parts "${KWIN_VERSION}")
list(GET _parts 0 KWIN_VERSION_MAJOR)
list(GET _parts 1 KWIN_VERSION_MINOR)
list(GET _parts 2 KWIN_VERSION_PATCH)

configure_file(gen/config-kwin.h.in ${CMAKE_CURRENT_BINARY_DIR}/gen/config-kwin.h @ONLY)
configure_file(gen/kwin_export.h.in ${CMAKE_CURRENT_BINARY_DIR}/gen/kwin_export.h @ONLY)

find_package(Qt6 REQUIRED COMPONENTS Core Gui Widgets Qml DBus)
find_package(KF6Config REQUIRED)
find_package(KF6CoreAddons REQUIRED)

add_library(catcursor-hide MODULE
    src/catcursorhide.cpp
    src/catcursorhide.h
    src/main.cpp
    src/metadata.json
)
set_target_properties(catcursor-hide PROPERTIES
    PREFIX ""
    OUTPUT_NAME "kwin_effect_catcursor"
)
target_include_directories(catcursor-hide PRIVATE
    ${KWIN_SRC}/src
    ${CMAKE_CURRENT_BINARY_DIR}/gen
)
target_link_libraries(catcursor-hide PRIVATE
    Qt6::Core
    Qt6::Gui
    Qt6::Widgets
    Qt6::Qml
    Qt6::DBus
    KF6::ConfigCore
    KF6::ConfigGui
    KF6::CoreAddons
    kwin
)
