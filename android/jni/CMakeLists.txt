# Build NDK della libreria nativa omh_llama (binding JNI a llama.cpp).
#
# Requisito: llama.cpp deve essere presente in ${CMAKE_CURRENT_SOURCE_DIR}/llama.cpp
# (scaricato dallo script di CI, vedi .github/workflows/ci.yml).
# Questa CMakeLists non è stata eseguita localmente (nessun NDK disponibile).

cmake_minimum_required(VERSION 3.18)
project("omh_llama" C CXX)

set(CMAKE_C_STANDARD 99)
set(CMAKE_CXX_STANDARD 17)

# llama.cpp viene compilato come sottomodulo.
set(LLAMA_DIR "${CMAKE_CURRENT_SOURCE_DIR}/llama.cpp")
if (NOT EXISTS "${LLAMA_DIR}/llama.h" AND NOT EXISTS "${LLAMA_DIR}/include/llama.h")
    message(FATAL_ERROR "llama.cpp non trovato in ${LLAMA_DIR}. Eseguire lo script di CI che lo scarica prima di compilare la JNI.")
endif()

add_subdirectory("${LLAMA_DIR}" "${CMAKE_CURRENT_BINARY_DIR}/llama" EXCLUDE_FROM_ALL)

add_library(omh_llama SHARED
    omh_llama.c
)

target_link_libraries(omh_llama PUBLIC llama)
target_include_directories(omh_llama PRIVATE "${LLAMA_DIR}/include" "${LLAMA_DIR}/common")

# Solo le ABI supportate dal telefono di destinazione.
set_target_properties(omh_llama PROPERTIES
    ANDROID_PLATFORM android-28
    LIBRARY_OUTPUT_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}/../app/src/main/jniLibs/${ANDROID_ABI}"
)
