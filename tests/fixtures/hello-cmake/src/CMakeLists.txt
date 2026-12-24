cmake_minimum_required(VERSION 3.15)
project(greeting C)

add_library(greeting STATIC greeting.c)
install(TARGETS greeting ARCHIVE DESTINATION lib)
