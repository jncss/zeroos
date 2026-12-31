/* Must match kernel_address in sd/config.txt. */
KERNEL_ADDR = 0x80000;

PAGE = 4K;
STACK_SIZE = 64K;
FATAL_STACK_SIZE = 16K;

CORES = 4;                      /* same as smp::CORES */

/* Below the kernel, from top to bottom: the stack, an unmapped page that detects its
 * overflow, and the stack used by fatal exceptions. These symbols are those of core
 * 0; those of each following core are __core_stack_size further down. */
__core_stack_size = STACK_SIZE + PAGE + FATAL_STACK_SIZE;
__stack_top = KERNEL_ADDR;
__stack_guard = __stack_top - STACK_SIZE - PAGE;
__fatal_stack_top = __stack_guard;
__ram_used_start = __stack_top - CORES * __core_stack_size;

ENTRY(_start)

SECTIONS
{
    . = KERNEL_ADDR;

    /* Code, constants and data go in separate pages: each part has its own
     * permissions (see src/mmu.rs). */
    .text : {
        KEEP(*(.text.boot))     /* _start must be the first byte of the image */
        *(.text .text.*)
    }
    . = ALIGN(PAGE);
    __text_end = .;

    .rodata : { *(.rodata .rodata.*) }
    . = ALIGN(PAGE);
    __rodata_end = .;

    .data : { *(.data .data.*) }

    .bss (NOLOAD) : ALIGN(16) {
        __bss_start = .;
        *(.bss .bss.*)
        *(COMMON)
        . = ALIGN(64);          /* whole cache line */
        __bss_end = .;
    }

    /DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
}

ASSERT(_start == KERNEL_ADDR, "_start is not at the beginning of the image")
ASSERT(__ram_used_start >= PAGE, "the stacks reach the first page")
ASSERT(__bss_end <= 2M, "the kernel does not fit in the first 2 MiB, which are mapped by pages")
