
; Read up to RDX bytes from standard input into RSI. A short read is final.
rakit_read:
    xor eax, eax
    test rdx, rdx
    jz .done
    xor edi, edi
    syscall
    cmp rax, -4
    je rakit_read
    test rax, rax
    js .failed
.done:
    ret
.failed:
    mov edi, 107
    jmp rakit_exit
