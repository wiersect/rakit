
; Open one component RSI[0..RDX] relative to directory EDI.
rakit_open_child:
    mov eax, -9                 ; EBADF, including the AT_FDCWD sentinel
    test edi, edi
    js .return
    mov eax, -36                ; ENAMETOOLONG
    cmp edx, 4095
    ja .return
    mov eax, -22                ; EINVAL
    test edx, edx
    jz .return
    sub rsp, 4096
    xor ecx, ecx
.copy:
    mov r8b, [rsi + rcx]
    test r8b, r8b
    jz .done
    cmp r8b, '/'
    je .done
    mov [rsp + rcx], r8b
    inc ecx
    cmp ecx, edx
    jb .copy
    mov byte [rsp + rcx], 0
    cmp word [rsp], 0x002e      ; "."
    je .done
    cmp word [rsp], 0x2e2e      ; ".."
    jne .open
    cmp byte [rsp + 2], 0
    je .done
.open:
    mov rsi, rsp
    mov edx, 0o2000000 | 0o400000 | 0o4000  ; O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK
.retry:
    mov eax, 257                ; openat, read-only
    syscall
    cmp rax, -4
    je .retry
    test eax, eax
    js .done
    mov edi, eax
.stat:
    ; Reuse the path buffer for fstat on the opened descriptor.
    mov eax, 5
    syscall
    cmp rax, -4
    je .stat
    test eax, eax
    js .close
    mov edx, [rsp + 24]         ; Linux x86-64 struct stat.st_mode
    and edx, 0o170000
    mov eax, edi
    cmp edx, 0o100000           ; S_IFREG
    je .done
    cmp edx, 0o040000           ; S_IFDIR
    je .done
    mov eax, -22
.close:
    mov r8d, eax
    mov eax, 3                  ; Close once and preserve the original error.
    syscall
    mov eax, r8d
.done:
    add rsp, 4096
.return:
    ret
