# VEYXON v1.2: Result-style error handling (no exceptions)

function divide(a, b)
    if b == 0
        return error "Cannot divide by zero"
    end
    return a / b
end

result = divide(10, 0)
if result is error
    show result.message
else
    show result.value
end
