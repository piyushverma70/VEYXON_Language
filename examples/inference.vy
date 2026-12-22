# VEYXON Milestone 5.3: Automatic Function Type Inference

# 1. Basic inference
function add(a, b)
    return a + b
end

show add(10, 20)
show add(30, 40)

# 2. Nested function calls
function double(n)
    return n * 2
end

function calculate(a, b)
    return double(a) + double(b)
end

show calculate(10, 20)

# 3. Boolean return
function is_adult(age)
    return age >= 18
end

show is_adult(22)

# 4. String return
function greet(name)
    return "Hello, {name}"
end

show greet("Piyush")

# 5. Recursive inference
function fact(n)
    if n <= 1
        return 1
    end
    return n * fact(n - 1)
end

show fact(5)
