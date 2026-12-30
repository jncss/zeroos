// Punt d'entrada. El firmware deixa el nucli 0 aquí en EL2, amb la MMU apagada,
// les interrupcions emmascarades i l'adreça del device tree a x0 (si n'hi ha).

.section .text.boot, "ax"
.global _start
_start:
    mrs     x1, mpidr_el1
    and     x1, x1, #0x3
    cbnz    x1, secondary_entry

    mov     x19, x0                 // guarda l'adreça del device tree
    bl      init_core

    ldr     x1, =__stack_top
    mov     sp, x1

    // Posa la .bss a zero.
    ldr     x1, =__bss_start
    ldr     x2, =__bss_end
1:  cmp     x1, x2
    b.hs    2f
    str     xzr, [x1], #8
    b       1b

2:  mov     x0, x19
    bl      kernel_main             // no torna mai

park:
    wfe
    b       park

// Entrada dels nuclis 1-3 (vegeu src/smp.rs). Fins que no activen la MMU no
// poden fer servir la pila ni cap dada compartida: els altres nuclis ja les
// tenen a les caches, i aquí encara no es veuen.
.global secondary_entry
secondary_entry:
    bl      init_core

    ldr     x1, =secondary_release
1:  ldr     x2, [x1]
    cbnz    x2, 2f
    wfe
    b       1b

2:  bl      mmu_enable

    mrs     x1, mpidr_el1
    and     x1, x1, #0x3
    ldr     x2, =__core_stack_size
    mul     x1, x1, x2
    ldr     x2, =__stack_top
    sub     x2, x2, x1
    mov     sp, x2
    bl      secondary_main          // no torna mai
    b       park

// Passa a EL1, si cal, i instal·la els vectors. No fa servir la pila.
init_core:
    mrs     x1, CurrentEL
    lsr     x1, x1, #2
    cmp     x1, #2
    b.lo    1f                      // ja som a EL1
    b.hi    park                    // EL3: el firmware mai no ens hi deixa

    mov     x1, #(1 << 31)          // HCR_EL2.RW: EL1 en AArch64
    msr     hcr_el2, x1
    mov     x1, #3                  // EL1 pot llegir el comptador i el timer físics
    msr     cnthctl_el2, x1
    msr     cntvoff_el2, xzr
    ldr     x1, =0x30d00800         // SCTLR_EL1: bits RES1; MMU i caches apagades
    msr     sctlr_el1, x1
    mov     x1, #0x3c5              // DAIF emmascarat, mode EL1h
    msr     spsr_el2, x1
    adr     x1, 1f
    msr     elr_el2, x1
    eret

1:  ldr     x1, =vectors
    msr     vbar_el1, x1
    isb
    ret

.ltorg

// Els nuclis 1-3 hi esperen un valor diferent de 0. Va a .data, i no a .bss,
// perquè valgui 0 des del principi, i ocupa tota una línia de cache.
.section .data.secondary_release, "aw"
.balign 64
.global secondary_release
secondary_release:
    .quad   0
.balign 64

// Vectors d'excepció. Només s'atenen les IRQ; la resta són fatals i en mostrem
// la causa.
.macro VECTOR index
    .balign 0x80
    mov     x0, #\index
    b       exception_entry
.endm

.section .text.vectors, "ax"
.balign 0x800
vectors:
    .irp i, 0, 1, 2, 3, 4
    VECTOR \i
    .endr

    .balign 0x80                    // 5: IRQ estant a EL1 amb SP_EL1
    b       irq_entry

    .irp i, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15
    VECTOR \i
    .endr

exception_entry:
    // Canvia de pila: potser l'excepció és justament que s'ha desbordat.
    mrs     x1, mpidr_el1
    and     x1, x1, #0x3
    ldr     x2, =__core_stack_size
    mul     x1, x1, x2
    ldr     x2, =__fatal_stack_top
    sub     x2, x2, x1
    mov     sp, x2
    mrs     x1, esr_el1
    mrs     x2, elr_el1
    mrs     x3, far_el1
    bl      exception_handler       // no torna mai

// Desa el que irq_handler pot modificar (AAPCS64: x0-x18 i x30) i l'estat de
// retorn. No hi ha registres FP perquè el kernel no els fa servir.
irq_entry:
    sub     sp, sp, #176
    stp     x0, x1, [sp, #0]
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x30, [sp, #144]
    mrs     x0, elr_el1
    mrs     x1, spsr_el1
    stp     x0, x1, [sp, #160]

    bl      irq_handler

    ldp     x0, x1, [sp, #160]
    msr     elr_el1, x0
    msr     spsr_el1, x1
    ldp     x0, x1, [sp, #0]
    ldp     x2, x3, [sp, #16]
    ldp     x4, x5, [sp, #32]
    ldp     x6, x7, [sp, #48]
    ldp     x8, x9, [sp, #64]
    ldp     x10, x11, [sp, #80]
    ldp     x12, x13, [sp, #96]
    ldp     x14, x15, [sp, #112]
    ldp     x16, x17, [sp, #128]
    ldp     x18, x30, [sp, #144]
    add     sp, sp, #176
    eret
