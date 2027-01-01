
; RAX contains the extended integer. The sign bit of R8 requests a minus.
; At most 21 bytes are needed for the sign, digits and newline.
rakit_print_integer:
    sub rsp, 24
    lea rsi, [rsp + 23]
    mov byte [rsi], 10
    test r8, r8
    jns .magnitude
    ; The unsigned magnitude of i64::MIN is representable in RAX.
    neg rax
.magnitude:
    mov ecx, 10
.digit:
    xor edx, edx
    div rcx
    add dl, '0'
    dec rsi
    mov [rsi], dl
    test rax, rax
    jnz .digit
    test r8, r8
    jns .write
    dec rsi
    mov byte [rsi], '-'
.write:
    lea rdx, [rsp + 24]
    sub rdx, rsi
    call rakit_write
    add rsp, 24
    ret
