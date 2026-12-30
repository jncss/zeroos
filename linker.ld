/* Ha de coincidir amb kernel_address de sd/config.txt. */
KERNEL_ADDR = 0x80000;

PAGE = 4K;
STACK_SIZE = 64K;
FATAL_STACK_SIZE = 16K;

CORES = 4;                      /* com smp::CORES */

/* Per sota del kernel, de dalt a baix: la pila, una pàgina sense mapejar que en
 * detecta el desbordament i la pila que fan servir les excepcions fatals. Aquests
 * símbols són els del nucli 0; els de cada nucli següent queden
 * __core_stack_size més avall. */
__core_stack_size = STACK_SIZE + PAGE + FATAL_STACK_SIZE;
__stack_top = KERNEL_ADDR;
__stack_guard = __stack_top - STACK_SIZE - PAGE;
__fatal_stack_top = __stack_guard;
__ram_used_start = __stack_top - CORES * __core_stack_size;

ENTRY(_start)

SECTIONS
{
    . = KERNEL_ADDR;

    /* Codi, constants i dades van en pàgines separades: cada part té els seus
     * permisos (vegeu src/mmu.rs). */
    .text : {
        KEEP(*(.text.boot))     /* _start ha de ser el primer byte de la imatge */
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
        . = ALIGN(64);          /* línia de cache sencera */
        __bss_end = .;
    }

    /DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
}

ASSERT(_start == KERNEL_ADDR, "_start no és al principi de la imatge")
ASSERT(__ram_used_start >= PAGE, "les piles arriben a la primera pàgina")
ASSERT(__bss_end <= 2M, "el kernel no cap als primers 2 MB, mapejats per pàgines")
