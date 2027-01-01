
; Write the entire byte range [rsi, rsi + rdx) to standard output.
rakit_write:
    mov eax, 1
    mov edi, 1
    syscall
    cmp rax, -4
    je rakit_write
    test rax, rax
    jle .failed
    add rsi, rax
    sub rdx, rax
    jnz rakit_write
    ret
.failed:
    mov edi, 104
    jmp rakit_exit
