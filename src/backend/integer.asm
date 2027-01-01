
; Input is a sign-extended i32 or a zero-extended u32 in rax.
; At most 12 bytes are needed for the sign, digits and newline.
rakit_print_integer:
    sub rsp, 24
    lea rsi, [rsp + 15]
    mov byte [rsi], 10
    mov r8, rax
    test rax, rax
    jns .magnitude
    neg rax
.magnitude:
    mov ecx, 10
.digit:
    xor edx, edx
    div ecx
    add dl, '0'
    dec rsi
    mov [rsi], dl
    test eax, eax
    jnz .digit
    test r8, r8
    jns .write
    dec rsi
    mov byte [rsi], '-'
.write:
    lea rdx, [rsp + 16]
    sub rdx, rsi
    call rakit_write
    add rsp, 24
    ret
