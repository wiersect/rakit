
; Write all RDX bytes at RSI to descriptor EDI and return the total count.
rakit_write:
    mov edi, 1
rakit_write_fd:
    mov r8, rdx
    test rdx, rdx
    jz .done
.retry:
    mov eax, 1
    syscall
    cmp rax, -4
    je .retry
    test rax, rax
    jle .failed
    add rsi, rax
    sub rdx, rax
    jnz .retry
.done:
    mov rax, r8
    ret
.failed:
    mov edi, 104
    jmp rakit_exit
