# Optional override for packagers and cross builds.
if(DEFINED ENV{WD_FFI_LIBRARY})
  file(TO_CMAKE_PATH "$ENV{WD_FFI_LIBRARY}" WD_FFI)
else()
  find_program(CARGO cargo REQUIRED)
  get_filename_component(ROOT "${CMAKE_CURRENT_SOURCE_DIR}/../.." ABSOLUTE)
  set(PROFILE "$<IF:$<CONFIG:Debug>,debug,release>")
  set(WD_FFI "${ROOT}/target/${PROFILE}/${CMAKE_SHARED_LIBRARY_PREFIX}wd_ffi${CMAKE_SHARED_LIBRARY_SUFFIX}")
  add_custom_target(wd_rust
    COMMAND ${CMAKE_COMMAND} -E env --unset=CARGO_BUILD_TARGET
      "${CARGO}" build --locked -p wd-ffi --target-dir "${ROOT}/target" "$<$<NOT:$<CONFIG:Debug>>:--release>"
    WORKING_DIRECTORY "${ROOT}" COMMAND_EXPAND_LISTS VERBATIM)
  add_dependencies(${BINARY_NAME} wd_rust)
endif()
install(FILES "${WD_FFI}" DESTINATION "${INSTALL_BUNDLE_LIB_DIR}" COMPONENT Runtime)
