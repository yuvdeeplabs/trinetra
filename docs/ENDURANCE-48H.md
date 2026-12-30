# 48-hour endurance and Insights validation

Prepared, not yet run. Two days are needed because Insights compares hours with their own history.
Both scripts only read: they never start, stop or change Trinetra.

1. Install the isolated test build ("Trinetra V2 Test"). It has its own identity and data folder, so an
   installed Trinetra stays as it is. Start it, agree to the usage records to count, and close its window:
   monitoring goes on in the tray.
2. Find its process: `Get-Process trinetra | Select-Object Id, Path, StartTime`, and take the id whose
   path is the test build's.
3. In PowerShell, in this repository:
   `powershell -ExecutionPolicy Bypass -File packaging\endurance\sample.ps1 -RootPid <id> -Out <empty folder> -Hours 48`
   Leave it running. Use the computer as usual; opening the window, sleep and network changes are part
   of the test. Don't restart Trinetra: the run ends with the process.
4. Afterwards: `python packaging\endurance\report.py <folder> "$env:LOCALAPPDATA\app.trinetra.v2test"`.
   (After less than 48 hours it reports what there is and says so.)

| Check | Passes when |
|---|---|
| Ran without ending | 48 h, the same process throughout |
| Processor | under 1 % of one core on average with the window closed |
| Memory, handles, threads | after 2 h of warm-up, no rising trend: under 10 MB, 200 and 5 a day |
| Traffic | stored bytes within 0.5 % of the network adapters' own counters |
| Gaps | each explained by a suspend |
| System history | over 99 % of the minutes the computer was awake |
| Crashes, databases | none; `quick_check` ok |
| Insights | read by a person: each finding is true, was unusual, and is worth telling; note what is missing |

`CHECK` means that a person decides; it is not a pass. The folder holds counters only, but the report
lists program names from Insights: keep it out of the repository.
