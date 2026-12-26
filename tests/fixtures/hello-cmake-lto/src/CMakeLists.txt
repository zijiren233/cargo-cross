cmake_minimum_required(VERSION 3.15)
project(greeting C CXX)

# A library built with interprocedural optimization is archived with the
# tools CMake knows for the compiler, which a toolchain has to name
include(CheckIPOSupported)
check_ipo_supported(RESULT supported OUTPUT output)
if(NOT supported)
    message(FATAL_ERROR "CMake takes interprocedural optimization for unsupported: ${output}")
endif()

add_library(greeting STATIC greeting.cc)
set_property(TARGET greeting PROPERTY INTERPROCEDURAL_OPTIMIZATION TRUE)
install(TARGETS greeting ARCHIVE DESTINATION lib)
