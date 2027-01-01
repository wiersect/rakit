
; EAX is the zero-extended i32 index. Return the original argument address
; in RSI and its byte count in EDX. Linux terminates each argument with NUL.
rakit_argument:
    cmp eax, [r15]
    jae rakit_bounds
    mov rsi, [r15 + rax * 8 + 8]
    mov rdi, rsi
    xor eax, eax
    mov rcx, -1
    cld
    repne scasb
    not rcx
    lea edx, [rcx - 1]
    ret
