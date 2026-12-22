# VEYXON Milestone 4.3: Booleans, Logical Operators, and Else If

is_active = true
has_id: Bool = true
is_admin = false

show is_active
show is_admin

age = 20

if age >= 18 and has_id
    show "Access granted"
end

if not false
    show "This works"
end

if false and (10 / 0 == 0)
    show "Should never run (short-circuit)"
else
    show "Short-circuit 'and' worked"
end

if true or (10 / 0 == 0)
    show "Short-circuit 'or' worked"
end

if age < 13
    show "Child"
else if age < 18
    show "Teenager"
else if age < 60
    show "Adult"
else
    show "Senior"
end
