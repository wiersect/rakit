
; Open RSI[0..RDX] read-only. Validate the entire slice before issuing
; the system call so an embedded NUL cannot silently truncate the path.
rakit_open:
    cmp rdx, 4095
    ja .too_long
    sub rsp, 4096
    xor ecx, ecx
.copy:
    cmp rcx, rdx
    je .terminate
    mov al, [rsi + rcx]
    test al, al
    jz .invalid
    mov [rsp + rcx], al
    inc ecx
    jmp .copy
.terminate:
    mov byte [rsp + rcx], 0
    mov rdi, rsp
    xor esi, esi
    xor edx, edx
.retry:
    mov eax, 2
    syscall
    cmp rax, -4
    je .retry
    add rsp, 4096
    ret
.invalid:
    mov eax, -22
    add rsp, 4096
    ret
.too_long:
    mov eax, -36
    ret
