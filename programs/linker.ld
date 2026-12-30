/* Principi de la zona dels programes. Ha de coincidir amb USER de src/space.rs. */
USER = 0xC0000000;
PAGE = 4K;

ENTRY(_start)

/* Un segment per a cada tipus de permís. El kernel no en carrega cap que es pugui
 * escriure i executar alhora. */
PHDRS
{
    code      PT_LOAD FLAGS(5);     /* llegir i executar */
    constants PT_LOAD FLAGS(4);     /* llegir */
    data      PT_LOAD FLAGS(6);     /* llegir i escriure */
}

SECTIONS
{
    . = USER;
    .text : { *(.text .text.*) } :code

    . = ALIGN(PAGE);
    .rodata : { *(.rodata .rodata.*) } :constants

    . = ALIGN(PAGE);
    .data : { *(.data .data.*) } :data
    .bss (NOLOAD) : { *(.bss .bss.*) *(COMMON) } :data

    /DISCARD/ : { *(.comment) *(.note*) *(.eh_frame*) }
}
