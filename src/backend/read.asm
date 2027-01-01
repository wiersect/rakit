
; Read at most RDX bytes from descriptor EDI into RSI. Return the raw Linux
; result so the caller can choose whether to propagate an error or exit.
rakit_read:
    xor eax, eax
    test rdx, rdx
    jz .done
    syscall
    cmp rax, -4
    je rakit_read
.done:
    ret
