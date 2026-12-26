cmake_minimum_required(VERSION 3.21)
project(catcursor VERSION 1.0.0 LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)

find_package(Qt6 6.6 REQUIRED COMPONENTS Core Gui Widgets Qml Quick DBus WebChannel WebEngineQuick)
find_package(LayerShellQt REQUIRED)

qt_add_executable(catcursor
    src/main.cpp
    src/bridge.h
    src/overlay.h
    src/overlay.cpp
    src/input.h
    src/input.cpp
)

target_compile_definitions(catcursor PRIVATE HAVE_LAYERSHELL)

qt_add_resources(catcursor "catcursor_resources"
    PREFIX "/"
    BASE "${CMAKE_CURRENT_SOURCE_DIR}"
    FILES
        qml/Overlay.qml
        qml/Laser.qml
        web/index.html
        web/desktop.js
        web/glue.js
        web/cat.js
        web/yarn.js
        kwin/position.js
        icons/AppIcon.png
)

target_link_libraries(catcursor PRIVATE
    Qt6::Core
    Qt6::Gui
    Qt6::Widgets
    Qt6::Qml
    Qt6::Quick
    Qt6::DBus
    Qt6::WebChannel
    Qt6::WebEngineQuick
    LayerShellQt::Interface
)
