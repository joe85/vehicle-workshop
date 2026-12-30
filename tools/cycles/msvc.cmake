# MSVC 19.43 crashes with C1001 in math_float4.h when optimizing the AVX2
# kernel with /fp:fast. Wait for Cycles to define its CPU target so the
# override applies only to this translation unit.
if(MSVC_VERSION EQUAL 1943)
  cmake_language(DEFER CALL set_property
    SOURCE "${CMAKE_SOURCE_DIR}/src/kernel/device/cpu/kernel_avx2.cpp"
    TARGET_DIRECTORY cycles_kernel_cpu APPEND PROPERTY COMPILE_OPTIONS /fp:precise)
endif()
