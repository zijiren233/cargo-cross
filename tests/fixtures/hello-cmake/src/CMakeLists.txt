cmake_minimum_required(VERSION 3.15)
project(greeting C)

# The library of the prefix the build script hands over
find_path(TABLE_INCLUDE_DIR NAMES table.h)
find_library(TABLE_LIBRARY NAMES table)
if(NOT TABLE_INCLUDE_DIR OR NOT TABLE_LIBRARY)
    message(FATAL_ERROR "the prefix of the table library was not found: "
        "${TABLE_INCLUDE_DIR} ${TABLE_LIBRARY}")
endif()

add_library(greeting STATIC greeting.c)
target_include_directories(greeting PRIVATE "${TABLE_INCLUDE_DIR}")
install(TARGETS greeting ARCHIVE DESTINATION lib)
