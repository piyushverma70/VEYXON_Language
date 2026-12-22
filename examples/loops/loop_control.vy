# VEYXON Milestone 6.2: Break and Continue

var count = 0

while count < 10
    count = count + 1

    if count == 3
        continue
    end

    if count == 7
        break
    end

    show count
end

for n in 1..6
    if n == 2
        continue
    end
    if n == 5
        break
    end
    show n
end
