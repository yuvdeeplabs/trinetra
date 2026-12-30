# Collector coverage

Tested: ran on real hardware or a CI machine. Supported: implemented, not yet run there. Unavailable: with the reason.

| What | Windows | Linux | macOS | Rights |
|---|---|---|---|---|
| Process list, CPU, parent, start | Tested | Supported | Supported | User |
| Private and resident memory per process | Tested | Unavailable (total resident only) | Unavailable (total resident only) | User |
| Commit, kernel, standby, compressed memory | Tested | Unavailable: not implemented | Unavailable: not implemented | User |
| GPU busy, engines, dedicated and shared memory per process | Tested | Unavailable: not implemented | Unavailable: not implemented | User |
| GPU temperature and power | Tested (NVIDIA) | See `COMPATIBILITY.md` | See `COMPATIBILITY.md` | User |
| Input/output per process (all of it, not only disks) | Tested | Unavailable: not implemented | Unavailable: not implemented | User |
| Local client and server of a connection | Tested | Supported | Unavailable: not implemented | User |
| Windows services in a process | Tested | – | – | User |
| Traffic per program | Tested | See `COMPATIBILITY.md` | See `COMPATIBILITY.md` | Capture driver |
| File changes in chosen folders | Tested | Supported | Supported | User |
| Which program changed a file | Unavailable without administrator rights | same | same | – |

## Limits worth knowing

- **Program files:** without administrator rights Windows gives the path of fewer than half of the processes.
  The others are named by their process name.
- **Publisher and version** are what the file declares. The signature is not checked.
- **GPU memory per program can add up to more than the card has:** Windows counts shared surfaces once per program. A program's
  figure above what the whole card has in use, or far above what the program reserved there (the desktop
  compositor's often is), is shown as unknown.
- **Memory:** what is in use is split into programs' own memory, compressed memory, kernel memory and memory
  waiting to be written. The rest is shared libraries, mapped files, GPU memory in RAM, page tables and
  drivers. Windows lists those only for administrators, so it is shown as one line.
- **Committed memory is not RAM.** A program can ask for 13 GB and hold very little of it.
- **File changes:** Windows can drop notifications when very many files change at once, and the library doesn't
  report that. "0 lost" is not proof of completeness. In a burst of 3,000 files, 813 were lost and counted.
- **File activity on macOS:** renames and deletions of the seconds before watching began can be reported too.
- **Model worker:** which process holds a loaded model is inferred from GPU memory; with doubt it stays unnamed.
