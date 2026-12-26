cmake_minimum_required(VERSION 3.15)
project(greeting C)

add_library(greeting STATIC greeting.c)
install(TARGETS greeting ARCHIVE DESTINATION lib)

# The version information of the executable, compiled by the resource
# compiler of the target
enable_language(RC)
add_library(versioninfo OBJECT version.rc)
install(FILES "$<TARGET_OBJECTS:versioninfo>" DESTINATION obj)
