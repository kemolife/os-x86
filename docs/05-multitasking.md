# 05 — Multitasking

## Why we need it

A single thread of execution can only do one thing. Multitasking lets several
**tasks** (here, kernel threads) make progress "at the same time" by rapidly
switching the CPU between them. It's the basis for a responsive system and,
later, for running user programs.

Our tasks are **ring-0 kernel threads**: they all run at full privilege and
share one address space (one page directory), so switching between them is just
swapping the CPU's stack — no `CR3` reload, no **TSS** (Task State Segment, only
needed for privilege-level changes) yet.

## File structure

```
cpu/switch.asm        switch_context — the low-level stack swap (assembly)
mono/src/proc/task.rs      task table, spawn(), scheduler, sleep()
mono/src/proc/mod.rs        re-exports
kcore/src/cpu/timer.rs      timer IRQ calls schedule() + wakes sleepers
```

## How it works

### 1. The context switch (`cpu/switch.asm`)

A task's entire CPU state, when it isn't running, lives **on its own stack**.
`switch_context(save_old_esp, new_esp)` saves the current state and loads
another's:

```asm
switch_context:
    pushf                 ; save EFLAGS
    pusha                 ; save all 8 general registers
    mov  eax, [esp+40]    ; arg: where to store the old ESP
    mov  edx, [esp+44]    ; arg: the new ESP to switch to
    mov  [eax], esp       ; remember where we left off
    mov  esp, edx         ; switch stacks  <-- the actual context switch
    popa                  ; restore the other task's registers
    popf                  ; restore its EFLAGS
    ret                   ; return into the other task
```

The trick: after `mov esp, edx` every `pop` reads the *other* task's saved
values. The function "returns" into a completely different task.

### 2. Tasks and the table (`task.rs`)

```rust
struct Task { esp: u32, stack: u32, id: u32, state: State, wake_tick: u32 }
enum State { Unused, Ready, Running, Blocked, Finished }
```

`spawn(entry)` allocates a stack and hand-crafts a fake saved-context on it so
the first switch "returns" into `entry`:

```
[ entry address ]   <- the final `ret` jumps here
[ EFLAGS = 0x202 ]  <- popf loads this (0x202 has the Interrupt Flag set)
[ 8 zero dwords  ]  <- popa loads these (scratch)
```

When `entry` eventually returns, it lands on a `task_exit` trampoline that marks
the task `Finished` and yields forever — the scheduler then ignores it.

### 3. The scheduler (`schedule()`)

Round-robin: starting after the current task, find the next `Ready`/`Running`
task and `switch_context` to it. `Blocked` (sleeping) and `Finished` tasks are
skipped. An always-runnable **idle task** (a `hlt` loop) is spawned at init so
the scheduler never runs out of choices when everything else is asleep.

### 4. Preemption (`timer.rs`)

The 50 Hz timer IRQ calls `schedule()` on every tick (after waking any due
sleepers). That's what makes it *preemptive* — a task doesn't have to
cooperate; the timer forcibly switches it out.

### 5. `sleep(ms)`

```rust
pub unsafe fn sleep(ms: u32) {
    let wake = ticks() + ms * TIMER_HZ / 1000;
    TASKS[CURRENT].wake_tick = wake;
    TASKS[CURRENT].state = State::Blocked;   // stop scheduling me
    schedule();                              // give the CPU away now
}
```

The task is marked `Blocked` and yields immediately. Each timer tick,
`wake_sleepers` flips any task whose deadline passed back to `Ready`. So sleeping
costs **zero CPU** — the difference from a busy-wait loop.

## How to test it — and what the output means

Add two threads to `mono/src/kernel.rs`:

```rust
extern "C" fn thread_a() {
    for _ in 0..4 {
        kcore::kprintf!("[A]");
        unsafe { crate::proc::sleep(1000) };
    }
    kcore::kprintf!("[A done]");
}

extern "C" fn thread_b() {
    for _ in 0..12 {
        kcore::kprintf!("[B]");
        for i in 0..100_000_000u32 {
            core::hint::black_box(i); // stay busy, never yield
        }
    }
    kcore::kprintf!("[B done]");
}
```

Start them in `kernel_main`, between `proc::init()` and `proc::enable()`:

```rust
crate::proc::spawn(thread_a);
crate::proc::spawn(thread_b);
```

Then run `make run-mono`. The letters mix, for example:

```
[A][B][B][B][A][B][B][A][B][B][A][B][B][A done][B][B][B][B][B done]
```

The exact order depends on the speed of your machine.

- `thread_b` never gives up the CPU, yet `[A]` keeps appearing. The 50 Hz timer
  **preempts** it and switches tasks. The shell also keeps working.
- While `thread_a` sleeps it is `Blocked` and uses no CPU, so `[A]` appears about
  once a second and `thread_b` gets the time in between.
- `[A done]` and `[B done]` mean both threads returned and exited cleanly through
  `task_exit`.

Without any code changes, `ps` in the shell lists the boot task and the idle task.
