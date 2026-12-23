# Reproducible cross-engine compute benchmark: arithmetic, loops, function calls

function fib(n: i32)
    if n <= 1
        return n
    end
    return fib(n - 1) + fib(n - 2)
end

function mix_step(a: i32, b: i32)
    return (a * 3 + b) % 1000003
end

var acc: i32 = 0
for i in 1..20000
    acc = mix_step(acc, i)
end

f = fib(20)
show acc
show f
