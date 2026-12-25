# The Sessions panel inside Konsole. Konsole doesn't install the headers plugins need, so
# KONSOLE_SOURCE has to point at the source of the same release (install.sh fetches it).
cmake_minimum_required(VERSION 3.22)
project(konsole_capture_panel CXX)
set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_CXX_VISIBILITY_PRESET hidden)
find_package(ECM REQUIRED NO_MODULE)
set(CMAKE_MODULE_PATH ${ECM_MODULE_PATH})
find_package(Qt6 REQUIRED COMPONENTS DBus Widgets)
find_package(KF6 REQUIRED COMPONENTS CoreAddons XmlGui ConfigWidgets)
configure_file(panel.in.json panel.json)
# Which optional features Konsole was built with. The panel uses nothing they affect.
file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/config-konsole.h" "#pragma once\n#define HAVE_DBUS 1\n")
file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/konsoleapp_export.h" "#pragma once\n#define KONSOLEAPP_EXPORT\n")
file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/konsoleprivate_export.h" "#pragma once\n#define KONSOLEPRIVATE_EXPORT\n")
# Konsole's own libraries aren't linked: they are loaded already, and their names change with
# every bugfix release.
add_library(konsole_captureplugin MODULE panel.cpp)
set_target_properties(konsole_captureplugin PROPERTIES PREFIX "")
target_include_directories(konsole_captureplugin PRIVATE "${CMAKE_CURRENT_BINARY_DIR}")
target_include_directories(konsole_captureplugin SYSTEM PRIVATE "${KONSOLE_SOURCE}/src")
target_link_libraries(konsole_captureplugin PRIVATE Qt6::DBus Qt6::Widgets KF6::CoreAddons KF6::XmlGui KF6::ConfigWidgets)
