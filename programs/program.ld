/* Memory map of a program. Cargo also gives it to the projects that use this library: they ask for
 * it with "-Tprogram.ld" (see build.rs).
 *
 * Start of the program area. Must match USER in src/space.rs. */
USER = 0xC0000000;
PAGE = 4K;

ENTRY(_start)

/* One segment for each kind of permission. The kernel does not load any that is both
 * writable and executable. */
PHDRS
{
    code      PT_LOAD FLAGS(5);     /* read and execute */
    constants PT_LOAD FLAGS(4);     /* read */
    version   PT_NOTE FLAGS(4);     /* version of the system calls, inside the constants */
    data      PT_LOAD FLAGS(6);     /* read and write */
}

SECTIONS
{
    . = USER;
    .text : { *(.text .text.*) } :code

    . = ALIGN(PAGE);
    .note.zeroos : { KEEP(*(.note.zeroos)) } :constants :version
    .rodata : { *(.rodata .rodata.*) } :constants

    . = ALIGN(PAGE);
    .data : { *(.data .data.*) } :data
    .bss (NOLOAD) : { *(.bss .bss.*) *(COMMON) } :data

    /DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
}
