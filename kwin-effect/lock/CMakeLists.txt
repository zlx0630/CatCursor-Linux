cmake_minimum_required(VERSION 3.21)
project(catcursor-lock LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
find_package(Qt6 REQUIRED COMPONENTS Widgets DBus Qml)
find_package(KWin 6.8 REQUIRED)
find_program(CARGO cargo REQUIRED)

# 动作模块与桌面共用源码，锁屏插件独立构建，不改变主程序的依赖和启动方式。
set(lib "${CMAKE_CURRENT_BINARY_DIR}/cargo/release/libcatcursor_lock.a")
add_custom_target(lock_motion
    COMMAND "${CARGO}" build --manifest-path "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml"
            --target-dir "${CMAKE_CURRENT_BINARY_DIR}/cargo" --release --locked
    BYPRODUCTS "${lib}" VERBATIM)
add_library(catcursorlock MODULE LockChase.cpp)
add_dependencies(catcursorlock lock_motion)
target_link_libraries(catcursorlock PRIVATE KWin::kwin "${lib}")
target_link_options(catcursorlock PRIVATE -Wl,--exclude-libs,ALL -Wl,-z,defs)

# 先在 QML 中核对版本，KWin 更新后不加载旧 ABI 的本地模块。
set(root "share/kwin/scripts/catcursor-lock")
configure_file(main.qml.in main.qml @ONLY)
install(FILES metadata.json DESTINATION "${root}")
install(FILES "${CMAKE_CURRENT_BINARY_DIR}/main.qml" Chase.qml DESTINATION "${root}/contents/ui")
install(FILES qmldir DESTINATION "${root}/contents/ui/core")
install(TARGETS catcursorlock LIBRARY DESTINATION "${root}/contents/ui/core")
