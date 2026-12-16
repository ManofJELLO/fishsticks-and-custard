# ggml's CPU code for several kinds of processor, each a small library, for a
# release: fscd picks the best one the PC can run (crates/fsc-audio/src/cpu.rs).
# The code built into a release runs anywhere, and so has no AVX2: whisper
# without a GPU then takes about five times as long.
#
#   cmake -S packaging/cpu-code -B <build> -DWHISPER=<whisper.cpp> -DCMAKE_BUILD_TYPE=Release
#   cmake --build <build> --config Release
#
# puts them in <build>/out. (cpu.rs says which processor gets which; a new one
# here needs a line there.) WHISPER must be the copy in the whisper-rs-sys
# crate fscd is built with; build.sh finds it. Nothing to build but on x86.
cmake_minimum_required(VERSION 3.18)
project(fsc-cpu-code C CXX)

set(BUILD_SHARED_LIBS ON)
set(GGML_BACKEND_DL ON CACHE BOOL "" FORCE)
set(GGML_CPU_ALL_VARIANTS ON CACHE BOOL "" FORCE)
set(GGML_NATIVE OFF CACHE BOOL "" FORCE)
# As whisper-rs-sys builds it.
set(GGML_OPENMP OFF CACHE BOOL "" FORCE)
set(WHISPER_BUILD_TESTS OFF CACHE BOOL "" FORCE)
set(WHISPER_BUILD_EXAMPLES OFF CACHE BOOL "" FORCE)
set(WHISPER_BUILD_SERVER OFF CACHE BOOL "" FORCE)
add_subdirectory("${WHISPER}" whisper EXCLUDE_FROM_ALL)

# From 2008's processors to AVX2 (2013 on, but not in every Celeron and
# Pentium) and the AVX-VNNI in recent ones.
set(libs ggml-cpu-sse42 ggml-cpu-sandybridge ggml-cpu-haswell ggml-cpu-alderlake)
add_custom_target(cpu-code ALL DEPENDS ${libs})

# The base library goes beside them, by one plain name.
set_property(TARGET ggml-base PROPERTY VERSION)
set_property(TARGET ggml-base PROPERTY SOVERSION)
foreach (lib ggml-base ${libs})
    set_target_properties(${lib} PROPERTIES
        RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/out$<0:>"
        LIBRARY_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/out$<0:>"
        BUILD_WITH_INSTALL_RPATH ON
        INSTALL_RPATH "$ORIGIN")
endforeach()
