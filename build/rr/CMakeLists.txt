cmake_minimum_required(VERSION 3.21)
project(tileink_rr LANGUAGES CXX)
find_path(VULKAN_HEADERS vulkan/vulkan.h HINTS "$ENV{VULKAN_SDK}/Include" REQUIRED)
add_library(tileink_rr SHARED rr.cpp)
target_compile_features(tileink_rr PRIVATE cxx_std_20)
target_include_directories(tileink_rr PRIVATE "${DLSS_SDK}/include" "${VULKAN_HEADERS}")
target_link_libraries(tileink_rr PRIVATE "${DLSS_SDK}/lib/Windows_x86_64/khr/x64/nvsdk_ngx_khr_d.lib" d3d12 dxgi dxguid)
add_custom_command(TARGET tileink_rr POST_BUILD COMMAND ${CMAKE_COMMAND} -E copy_if_different
    "${DLSS_SDK}/lib/Windows_x86_64/rel/nvngx_dlssd.dll"
    "${DLSS_SDK}/lib/Windows_x86_64/rel/nvngx_dlss.dll" "$<TARGET_FILE_DIR:tileink_rr>")
