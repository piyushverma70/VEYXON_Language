# M7.6 Benchmark C: Frequent Calls, Nested Calls, Recursion & Bounded Stack
function leaf_mix(a: i32, b: i32)
    return (a * 7 + b) % 1000003
end

function mid_step(x: i32, y: i32)
    return leaf_mix(x + 1, y)
end

function fib(n: i32)
    if n <= 1
        return n
    end
    return fib(n - 1) + fib(n - 2)
end

function sum_down(n: i32, acc: i32)
    if n <= 0
        return acc
    end
    return sum_down(n - 1, (acc + n) % 1000003)
end

var call_acc: i32 = 0
for i in 1..=50000
    call_acc = mid_step(i, call_acc)
end

var stack_acc: i32 = 0
for rep in 1..=400
    stack_acc = (stack_acc + sum_down(40, 0)) % 1000003
end

show call_acc
show fib(26)
show stack_acc
