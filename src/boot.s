// Entry point. The firmware leaves core 0 here in EL2, with the MMU off and interrupts
// masked.

.section .text.boot, "ax"
.global _start
_start:
    mrs     x1, mpidr_el1
    and     x1, x1, #0x3
    cbnz    x1, secondary_entry

    bl      init_core

    ldr     x1, =__stack_top
    mov     sp, x1

    // Clear .bss.
    ldr     x1, =__bss_start
    ldr     x2, =__bss_end
1:  cmp     x1, x2
    b.hs    2f
    str     xzr, [x1], #8
    b       1b

2:  bl      kernel_main             // never returns

park:
    wfe
    b       park

// Entry of cores 1-3 (see src/smp.rs). Until they enable the MMU they cannot use the
// stack or any shared data: the other cores already have them in their caches, and they
// cannot be seen from here yet.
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
    bl      secondary_main          // never returns
    b       park

// Switches to EL1, if needed, and installs the vectors. Does not use the stack.
init_core:
    mrs     x1, CurrentEL
    lsr     x1, x1, #2
    cmp     x1, #2
    b.lo    1f                      // already in EL1
    b.hi    park                    // EL3: the firmware never leaves us there

    mov     x1, #(1 << 31)          // HCR_EL2.RW: EL1 in AArch64
    msr     hcr_el2, x1
    mov     x1, #3                  // EL1 may read the physical counter and timer
    msr     cnthctl_el2, x1
    msr     cntvoff_el2, xzr
    ldr     x1, =0x30d00800         // SCTLR_EL1: RES1 bits; MMU and caches off
    msr     sctlr_el1, x1
    mov     x1, #0x3c5              // DAIF masked, EL1h mode
    msr     spsr_el2, x1
    adr     x1, 1f
    msr     elr_el2, x1
    eret

    // Programs (EL0) cannot touch the timers or the performance counters, or use the FP
    // registers, which the kernel does not save.
1:  msr     cntkctl_el1, xzr
    msr     pmuserenr_el0, xzr
    msr     cpacr_el1, xzr
    msr     tpidrro_el0, xzr
    ldr     x1, =vectors
    msr     vbar_el1, x1
    isb
    ret

.ltorg

// Cores 1-3 wait here for a value other than 0. It goes in .data, not in .bss, so that it
// is 0 from the beginning, and it takes up a whole cache line.
.section .data.secondary_release, "aw"
.balign 64
.global secondary_release
secondary_release:
    .quad   0
.balign 64

// Exception vectors. Only IRQs and what programs (EL0) do are handled; the rest are kernel
// errors, which are fatal, and their cause is shown.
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

    .balign 0x80                    // 5: IRQ while in EL1 with SP_EL1
    b       irq_entry

    .irp i, 6, 7
    VECTOR \i
    .endr

    .balign 0x80                    // 8: call or error from a program
    b       user_exit
    .balign 0x80                    // 9: IRQ while running a program
    b       irq_entry

    .irp i, 10, 11, 12, 13, 14, 15
    VECTOR \i
    .endr

exception_entry:
    // Switch stacks: the exception may be precisely that it has overflowed.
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
    mov     x4, x30
    bl      exception_handler       // never returns

// Saves what irq_handler may modify (AAPCS64: x0-x18 and x30) and the return state. There
// are no FP registers because the kernel does not use them.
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
    tbz     w0, #0, 1f
    ldr     x1, [sp, #168]
    tst     x1, #0xf                // SPSR_EL1.M: 0 if it was in EL0
    b.eq    user_leave

1:  ldp     x0, x1, [sp, #160]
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

// extern "C" fn user_run(registers: *mut Registers)
//
// Enters EL0 with the registers in `registers` (see src/process.rs) and returns when the
// program makes a call or an error, with the values they had at that point. IRQs arriving
// in between are handled on top of this same stack. If one finds that the program must stop, it
// returns too, but then `registers` is not updated.
.section .text, "ax"
.global user_run
user_run:
    sub     sp, sp, #112
    stp     x19, x20, [sp, #0]
    stp     x21, x22, [sp, #16]
    stp     x23, x24, [sp, #32]
    stp     x25, x26, [sp, #48]
    stp     x27, x28, [sp, #64]
    stp     x29, x30, [sp, #80]
    str     x0, [sp, #96]

    msr     daifset, #2             // an IRQ here would change ELR and SPSR
    ldp     x1, x2, [x0, #248]
    ldr     x3, [x0, #264]
    msr     sp_el0, x1
    msr     elr_el1, x2
    msr     spsr_el1, x3
    ldp     x2, x3, [x0, #16]
    ldp     x4, x5, [x0, #32]
    ldp     x6, x7, [x0, #48]
    ldp     x8, x9, [x0, #64]
    ldp     x10, x11, [x0, #80]
    ldp     x12, x13, [x0, #96]
    ldp     x14, x15, [x0, #112]
    ldp     x16, x17, [x0, #128]
    ldp     x18, x19, [x0, #144]
    ldp     x20, x21, [x0, #160]
    ldp     x22, x23, [x0, #176]
    ldp     x24, x25, [x0, #192]
    ldp     x26, x27, [x0, #208]
    ldp     x28, x29, [x0, #224]
    ldr     x30, [x0, #240]
    ldp     x0, x1, [x0, #0]
    eret

// `irq_entry` jumps here instead of returning to a program that must stop.
user_leave:
    add     sp, sp, #176
    b       user_return

// Synchronous exception in EL0: the stack is just as `user_run` left it. Returns to its
// caller, with interrupts masked.
user_exit:
    sub     sp, sp, #16
    str     x0, [sp]
    ldr     x0, [sp, #16 + 96]
    stp     x1, x2, [x0, #8]
    stp     x3, x4, [x0, #24]
    stp     x5, x6, [x0, #40]
    stp     x7, x8, [x0, #56]
    stp     x9, x10, [x0, #72]
    stp     x11, x12, [x0, #88]
    stp     x13, x14, [x0, #104]
    stp     x15, x16, [x0, #120]
    stp     x17, x18, [x0, #136]
    stp     x19, x20, [x0, #152]
    stp     x21, x22, [x0, #168]
    stp     x23, x24, [x0, #184]
    stp     x25, x26, [x0, #200]
    stp     x27, x28, [x0, #216]
    stp     x29, x30, [x0, #232]
    ldr     x1, [sp], #16
    str     x1, [x0, #0]
    mrs     x1, sp_el0
    mrs     x2, elr_el1
    mrs     x3, spsr_el1
    mrs     x4, esr_el1
    mrs     x5, far_el1
    stp     x1, x2, [x0, #248]
    stp     x3, x4, [x0, #264]
    str     x5, [x0, #280]

user_return:
    ldp     x19, x20, [sp, #0]
    ldp     x21, x22, [sp, #16]
    ldp     x23, x24, [sp, #32]
    ldp     x25, x26, [sp, #48]
    ldp     x27, x28, [sp, #64]
    ldp     x29, x30, [sp, #80]
    add     sp, sp, #112
    ret
