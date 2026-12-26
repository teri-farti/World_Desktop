cmake_minimum_required(VERSION 3.13)
project(runner LANGUAGES CXX)

# Define the application target. To change its name, change BINARY_NAME in the
# top-level CMakeLists.txt, not the value here, or `flutter run` will no longer
# work.
#
# Any new source files that you add to the application should be added here.
add_executable(${BINARY_NAME}
  "main.cc"
  "native.cc"
  "my_application.cc"
  "${FLUTTER_MANAGED_DIR}/generated_plugin_registrant.cc"
)

# Apply the standard set of build settings. This can be removed for applications
# that need different build settings.
apply_standard_settings(${BINARY_NAME})

# Add preprocessor definitions for the application ID.
add_definitions(-DAPPLICATION_ID="${APPLICATION_ID}")

# Add dependency libraries. Add any application-specific dependencies here.
target_link_libraries(${BINARY_NAME} PRIVATE flutter)
target_link_libraries(${BINARY_NAME} PRIVATE PkgConfig::GTK)

target_include_directories(${BINARY_NAME} PRIVATE "${CMAKE_SOURCE_DIR}")

pkg_check_modules(PLATFORM REQUIRED IMPORTED_TARGET epoxy x11)
pkg_check_modules(VAAPI IMPORTED_TARGET libavcodec libavutil libdrm)
target_link_libraries(${BINARY_NAME} PRIVATE PkgConfig::PLATFORM ${CMAKE_DL_LIBS})
if(VAAPI_FOUND)
  target_compile_definitions(${BINARY_NAME} PRIVATE WD_VAAPI)
  target_link_libraries(${BINARY_NAME} PRIVATE PkgConfig::VAAPI)
endif()
# GTK3 still exposes StatusIcon for desktops supporting the XEmbed tray.
set_source_files_properties(native.cc PROPERTIES COMPILE_OPTIONS "-Wno-deprecated-declarations")
