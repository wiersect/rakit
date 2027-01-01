
; Return the raw result of one write, including short counts and errors.
; Callers decide whether to continue after a partial write.
rakit_file_write:
    xor eax, eax
    test rdx, rdx
    jz .done
.retry:
    mov eax, 1
    syscall
    cmp rax, -4
    je .retry
.done:
    ret
