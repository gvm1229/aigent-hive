"""Real console cancellation uses a hidden, private console and a disposable user root."""
import json
import os
from pathlib import Path
import subprocess
import unittest

from tests.conformance.support.harness import Phase1CliTestCase, read_yaml


FIXTURE = r'''
using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Threading;
using System.Text.RegularExpressions;
using System.Text;
using Microsoft.Win32.SafeHandles;
public static class SetupConsoleFixture {
    [StructLayout(LayoutKind.Explicit, Size=20)]
    public struct Record {
        [FieldOffset(0)] public ushort Type;
        [FieldOffset(4)] public int Down;
        [FieldOffset(8)] public ushort Repeat;
        [FieldOffset(10)] public ushort Key;
        [FieldOffset(14)] public ushort Character;
    }
    [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern SafeFileHandle CreateFile(string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern bool SetHandleInformation(SafeFileHandle handle, uint mask, uint flags);
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern bool SetStdHandle(int kind, SafeFileHandle handle);
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern uint GetConsoleProcessList([Out] uint[] processes, uint count);
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern bool GenerateConsoleCtrlEvent(uint kind, uint group);
    [DllImport("kernel32.dll", SetLastError=true)]
    static extern bool SetConsoleCtrlHandler(IntPtr handler, bool add);
    [DllImport("kernel32.dll", EntryPoint="WriteConsoleInputW", SetLastError=true)]
    static extern bool WriteConsoleInput(SafeFileHandle handle, [In] Record[] records, uint count, out uint written);
    static void Send(SafeFileHandle input, string text) {
        var records = new Record[text.Length];
        for(int i=0;i<text.Length;i++) records[i]=new Record { Type=1, Down=1, Repeat=1,
            Key=(ushort)(text[i]=='\r'?13:0), Character=text[i] };
        uint written;
        if(!WriteConsoleInput(input,records,(uint)records.Length,out written) || written!=records.Length)
            throw new InvalidOperationException("private input failed");
    }
    [StructLayout(LayoutKind.Sequential)] struct Point { public short X,Y; }
    [StructLayout(LayoutKind.Sequential)] struct Rectangle { public short Left,Top,Right,Bottom; }
    [StructLayout(LayoutKind.Sequential)] struct ScreenInfo { public Point Size,Cursor; public short Attributes; public Rectangle Window; public Point Maximum; }
    [DllImport("kernel32.dll")] static extern bool GetConsoleScreenBufferInfo(SafeFileHandle output,out ScreenInfo info);
    [DllImport("kernel32.dll",EntryPoint="ReadConsoleOutputCharacterW",CharSet=CharSet.Unicode)]
    static extern bool ReadConsoleOutputCharacter(SafeFileHandle output,[Out] char[] text,uint length,Point start,out uint read);
    static string OwnConsoleTail() {
        using(var output=CreateFile("CONOUT$",0x80000000,3,IntPtr.Zero,3,0,IntPtr.Zero)) {
            ScreenInfo info; if(!GetConsoleScreenBufferInfo(output,out info)) return "console unavailable";
            int end=info.Cursor.Y*info.Size.X+info.Cursor.X, count=Math.Min(end,12000), offset=end-count;
            var start=new Point {X=(short)(offset%info.Size.X),Y=(short)(offset/info.Size.X)};
            // Windows writes exactly `read` characters and no terminator. A StringBuilder here ran on
            // into the next memory, so a question on the screen could seem to end with a stray character.
            var text=new char[count]; uint read;
            return ReadConsoleOutputCharacter(output,text,(uint)count,start,out read)
                ? new string(text,0,(int)Math.Min(read,(uint)count)) : "console unreadable";
        }
    }
    // Hive renames progress files atomically; share Delete so polling never blocks that rename.
    static string ReadShared(string path) {
        using(var stream=new FileStream(path,FileMode.Open,FileAccess.Read,FileShare.ReadWrite|FileShare.Delete))
        using(var reader=new StreamReader(stream)) return reader.ReadToEnd();
    }
    // Tells a slow setup from a stuck one. Stuck: neither the saved progress, the screen nor the
    // process's CPU time moved for `idleLimit`. Slow: it still works after `totalLimit`.
    sealed class Watch {
        readonly Process child; readonly string journal; readonly long idleLimit,totalLimit;
        readonly Stopwatch total=Stopwatch.StartNew(), idle=Stopwatch.StartNew();
        readonly StringBuilder steps=new StringBuilder(); string state="",screen=""; double cpu,firstCpu;
        public Watch(Process child,string journal,long idleLimit=30000,long totalLimit=120000) {
            this.child=child; this.journal=journal; this.idleLimit=idleLimit; this.totalLimit=totalLimit;
            cpu=firstCpu=child.TotalProcessorTime.TotalMilliseconds;
        }
        public long Elapsed { get { return total.ElapsedMilliseconds; } }
        public double Cpu { get { return cpu-firstCpu; } }
        // False once the child ended or a limit passed.
        public bool Working() {
            if(child.HasExited) return false;
            string now=state;
            try { if(journal!=null && File.Exists(journal)) { string text=ReadShared(journal);
                now=Regex.Match(text,@"(?m)^phase: \S+").Value+", "+Regex.Match(text,@"(?m)^step: \S+").Value; } }
            catch(IOException) { }
            string tail=OwnConsoleTail(); double used=cpu;
            try { used=child.TotalProcessorTime.TotalMilliseconds; } catch(InvalidOperationException) { }
            if(now!=state) steps.Append("  "+total.ElapsedMilliseconds+" ms: "+now+"\n");
            if(now!=state || tail!=screen || used>cpu) idle.Restart();
            state=now; screen=tail; cpu=used;
            return idle.ElapsedMilliseconds<idleLimit && total.ElapsedMilliseconds<totalLimit;
        }
        public string Verdict() {
            if(child.HasExited) return "ended";
            return idle.ElapsedMilliseconds>=idleLimit ? "stuck" : "slow";
        }
        public string Report() {
            return "hive setup is "+Verdict()+": "+total.ElapsedMilliseconds+" ms waited, "+(long)Cpu+" ms CPU used, "
                +idle.ElapsedMilliseconds+" ms since it last moved\n"+steps;
        }
    }
    // 28: setup is stuck. 29: setup still works, but far too slowly.
    static int Finish(Process child,string progress,string[] args) {
        var watch=new Watch(child,progress);
        while(watch.Working()) Thread.Sleep(50);
        if(!child.HasExited) {
            File.WriteAllText(args[2]+".error.txt",watch.Report()+OwnConsoleTail(),new UTF8Encoding(false,false));
            return watch.Verdict()=="stuck" ? 28 : 29;
        }
        File.WriteAllText(args[2],"{\"exit_code\":"+child.ExitCode+",\"finish_ms\":"+watch.Elapsed+",\"finish_cpu_ms\":"+(long)watch.Cpu+"}");
        if(child.ExitCode!=0) File.WriteAllText(args[2]+".error.txt",watch.Report()+OwnConsoleTail(),new UTF8Encoding(false,false));
        return child.ExitCode;
    }
    static void WaitStep(Process child, string path, string step) {
        var deadline=Stopwatch.StartNew();
        while(deadline.ElapsedMilliseconds<15000 && !child.HasExited) {
            try { if(File.Exists(path) && ReadShared(path).Contains("step: "+step)) return; }
            catch(IOException) { }
            Thread.Sleep(25);
        }
        throw new InvalidOperationException("CLI did not reach the expected private question");
    }
    // Answer yes to the monitor, take every default, and kill the CLI while the wanted question waits.
    static void KillAtStep(Process child, SafeFileHandle input, string path, string wanted) {
        string answered="";
        var deadline=Stopwatch.StartNew();
        while(deadline.ElapsedMilliseconds<30000 && !child.HasExited) {
            string step="";
            try { step=Regex.Match(ReadShared(path),"(?m)^step: (\\S+)").Groups[1].Value; } catch(IOException) { }
            if(step.StartsWith(wanted)) { Thread.Sleep(100); child.Kill(); child.WaitForExit(); return; }
            if(step!="" && step!=answered) { Thread.Sleep(100); Send(input,step=="usage-monitor-enabled" ? "yes\r" : "\r"); answered=step; }
            Thread.Sleep(25);
        }
        throw new InvalidOperationException("CLI did not reach "+wanted+"; last answered "+answered);
    }
    static string WaitProjectStep(Process child, string root, string step) {
        string directory=Path.Combine(root,".hive/config/setup-progress/projects");
        string promptKo=step=="project-mode" ? "설정 방식을 골라 주세요." : "프로젝트 이름을 입력해 주세요.";
        string promptEn=step=="project-mode" ? "Choose a setup mode." : "Enter the project name.";
        long saved=-1,shown=-1;
        var deadline=Stopwatch.StartNew();
        while(deadline.ElapsedMilliseconds<15000 && !child.HasExited) {
            if(Directory.Exists(directory)) foreach(string path in Directory.GetFiles(directory,"*.yml")) {
                try {
                    if(ReadShared(path).Contains("step: "+step)) {
                        if(saved<0) saved=deadline.ElapsedMilliseconds;
                        // The journal precedes rendering. Wait for the actual console question before typing.
                        string screen=OwnConsoleTail();
                        if(screen.Contains(promptKo) || screen.Contains(promptEn)) {
                            if(shown<0) shown=deadline.ElapsedMilliseconds;
                            if(screen.TrimEnd().EndsWith(">")) return path;
                        }
                    }
                }
                catch(IOException) { }
            }
            Thread.Sleep(25);
        }
        throw new InvalidOperationException("project CLI did not display the expected private question: "+step
            +" (after "+deadline.ElapsedMilliseconds+" ms; saved at "+saved+", on screen at "+shown+", -1 is never; "
            +(child.HasExited ? "setup ended with "+child.ExitCode : "setup still runs, "+(long)child.TotalProcessorTime.TotalMilliseconds+" ms CPU")+")");
    }
    static int ProjectFlow(Process child, SafeFileHandle input, string[] args) {
        WaitProjectStep(child,args[1],"project-mode"); Send(input,"\r");
        string progress=WaitProjectStep(child,args[1],"project-name");
        if(args[3]=="project-quick") {
            Send(input,args[6]+"\r\r\ryes\r");
            return Finish(child,progress,args);
        }
        // Appears complete: the test reads it as soon as it exists.
        string ready=Path.Combine(args[6],"question.ready");
        File.WriteAllText(ready+".new",progress); File.Move(ready+".new",ready);
        var deadline=Stopwatch.StartNew();
        while(!File.Exists(Path.Combine(args[6],"continue-user"))) {
            // Only ends a driver whose test is gone; the test runs its own checks meanwhile.
            if(child.HasExited || deadline.ElapsedMilliseconds>60000) return 27;
            Thread.Sleep(25);
        }
        Send(input,"Connection loss fixture\r\r\ryes\r");
        return Finish(child,progress,args);
    }
    // An update from before 0.17.0 asks once where backups go (OV170-189), before any progress file
    // exists, so only the screen shows it. Enter keeps the default.
    static bool AsksBackupLocation() {
        string screen=OwnConsoleTail();
        return screen.Contains("Where should Hive keep the backups") && screen.TrimEnd().EndsWith(">");
    }
    // The finished update asks once about a cloud copy (OV170-284). Enter keeps knowledge here.
    static bool AsksCloudCopy() {
        string screen=OwnConsoleTail();
        return screen.Contains("Keep a copy of your Hive knowledge in a cloud too?") && screen.TrimEnd().EndsWith(">");
    }
    static int ReviewAll(Process child, SafeFileHandle input, string[] args, bool resumeUpdate=false, string quickLanguage=null, bool publicUpdate=false) {
        string path=Path.Combine(args[1],".hive/config/setup-progress/user.yml");
        string last=""; bool confirmed=false, backup=false, cloud=false; int answered=0;
        var deadline=Stopwatch.StartNew(); var watch=new Watch(child,path);
        if(publicUpdate) Send(input,"yes\r");
        while(!child.HasExited && (publicUpdate ? deadline.ElapsedMilliseconds<600000 : watch.Working())) {
            if(publicUpdate && !backup && AsksBackupLocation()) { Send(input,"\r"); backup=true; }
            if(publicUpdate && !cloud && AsksCloudCopy()) { Send(input,"\r"); cloud=true; }
            try {
                string state=ReadShared(path);
                if(state.Contains("phase: previewed") && !confirmed) { Send(input,"yes\r"); confirmed=true; }
                else if(state.Contains("phase: awaiting-answers")) {
                    var step=Regex.Match(state,@"(?m)^step: ([a-z0-9-]+)");
                    if(step.Success && step.Groups[1].Value!=last) {
                        last=step.Groups[1].Value;
                        if(resumeUpdate && last=="user-language") throw new InvalidOperationException("saved language asked twice");
                        Send(input,publicUpdate && last=="usage-monitor-enabled" ? "yes\r" : publicUpdate && last=="usage-warnings" ? "no\r" : quickLanguage!=null ? (last=="user-language" ? (quickLanguage=="ko" ? "1\r" : "2\r") : "\r") : resumeUpdate ? "\r" : last=="user-section" ? "1\r" : last=="user-mode" ? "2\r" : "\r");
                        answered++;
                    }
                }
            } catch(IOException) { }
            Thread.Sleep(25);
        }
        if(!child.HasExited) throw new InvalidOperationException("review timeout at "+last+(publicUpdate ? "" : "\n"+watch.Report()));
        File.WriteAllText(args[2],"{\"exit_code\":"+child.ExitCode+",\"questions\":"+answered+",\"confirmed\":"+(confirmed?"true":"false")+"}");
        if(publicUpdate || child.ExitCode!=0) File.WriteAllText(args[2]+".error.txt",OwnConsoleTail(),new UTF8Encoding(false,false));
        return child.ExitCode;
    }
    static int LegacyDirect(Process child, SafeFileHandle input, string[] args, bool publicUpdate=false) {
        string progress=Path.Combine(args[1],".hive/config/setup-progress/user.yml");
        string expected=Path.GetFullPath(Path.Combine(args[1],".hive/runtime/update/hive-direct-update-helper.exe"));
        Process helper=null; string last=""; bool confirmed=false; int answered=0;
        bool stop=!publicUpdate && args[3]!="legacy-direct", hold=args[3]=="legacy-deadline", stopped=false;
        bool parentExit=args[3]=="legacy-parent-exit", parentApply=args[3]=="legacy-parent-apply";
        bool late=args[3]=="legacy-late-slow", slow=args[3]=="legacy-slow" || late || parentApply;
        Process host=null; long currentStart=-1;
        long firstQuestion=-1;
        var deadline=Stopwatch.StartNew();
        // The two frozen 0.13.1 bootstrap questions precede the new question engine.
        Send(input,publicUpdate ? "yes\r" : "yes\rantigravity\r"); bool backup=false, cloud=false;
        try {
            while(deadline.ElapsedMilliseconds<(publicUpdate?600000:late?580000:hold?470000:150000)) {
                if(helper==null) foreach(var candidate in Process.GetProcessesByName("hive-direct-update-helper")) {
                    try {
                        if(candidate.Handle==IntPtr.Zero) { candidate.Dispose(); continue; }
                        if(String.Equals(Path.GetFullPath(candidate.MainModule.FileName),expected,StringComparison.OrdinalIgnoreCase)) {
                            if(helper!=null) throw new InvalidOperationException("multiple owned helpers");
                            helper=candidate;
                        } else candidate.Dispose();
                    } catch(System.ComponentModel.Win32Exception) { candidate.Dispose(); }
                }
                if(publicUpdate && !backup && AsksBackupLocation()) { Send(input,"\r"); backup=true; }
                if(publicUpdate && !cloud && AsksCloudCopy()) { Send(input,"\r"); cloud=true; }
                try {
                    string state=ReadShared(progress);
                    if(currentStart<0 && late && state.Contains("phase: awaiting-answers")) {
                        foreach(var candidate in Process.GetProcessesByName("hive")) {
                            try {
                                if(!candidate.HasExited && String.Equals(PlainPath(candidate.MainModule.FileName),PlainPath(args[0]),StringComparison.OrdinalIgnoreCase))
                                    currentStart=deadline.ElapsedMilliseconds-(long)(DateTime.UtcNow-candidate.StartTime.ToUniversalTime()).TotalMilliseconds;
                            } finally { candidate.Dispose(); }
                        }
                        if(currentStart<0) throw new InvalidOperationException("owned new updater start unavailable");
                    }
                    if(slow && host==null && File.Exists(Path.Combine(args[1],"slow-pid"))) {
                        int hostId;
                        if(Int32.TryParse(ReadShared(Path.Combine(args[1],"slow-pid")),out hostId)) {
                            host=Process.GetProcessById(hostId);
                            if(host.Handle==IntPtr.Zero || !String.Equals(PlainPath(host.MainModule.FileName),PlainPath(Environment.GetEnvironmentVariable("HIVE_TEST_PYTHON")),StringComparison.OrdinalIgnoreCase))
                                throw new InvalidOperationException("test host identity differs");
                        }
                    }
                    if(parentApply && host!=null && !stopped) { helper.Kill(); stopped=true; }
                    if(state.Contains("phase: previewed") && !confirmed && (!stop || slow)
                        && (!late || deadline.ElapsedMilliseconds-currentStart>=417000)) { Send(input,"yes\r"); confirmed=true; }
                    else if(state.Contains("phase: awaiting-answers")) {
                        var step=Regex.Match(state,@"(?m)^step: ([a-z0-9-]+)");
                        if(step.Success && step.Groups[1].Value!=last && !stopped) {
                            last=step.Groups[1].Value;
                            if(publicUpdate && last=="user-language") throw new InvalidOperationException("saved language asked twice");
                            if(firstQuestion<0) firstQuestion=deadline.ElapsedMilliseconds;
                            if(stop && !slow && last!="user-language") {
                                if(parentExit) { helper.Kill(); }
                                else if(!hold) Send(input,new string((char)26,1)+"\r");
                                stopped=true;
                            } else { Send(input,publicUpdate && last=="usage-monitor-enabled" ? "yes\r" : publicUpdate && last=="usage-warnings" ? "no\r" : last=="user-language" ? "1\r" : "\r"); answered++; }
                        }
                    }
                    if(helper!=null && helper.HasExited) {
                        if(stop) {
                            if((!stopped && !slow) || helper.ExitCode==0 || state.Contains("phase: complete") || confirmed!=slow) return 32;
                            if(!parentExit && !parentApply && helper.ExitCode!=2) return 32;
                            WaitPrivateExit(args[0],host);
                            File.WriteAllText(args[2],"{\"helper_exit_code\":"+helper.ExitCode+",\"questions\":"+answered+",\"confirmed\":"+(confirmed?"true":"false")+",\"question_wait_ms\":"+(deadline.ElapsedMilliseconds-firstQuestion)+",\"updater_elapsed_ms\":"+(currentStart<0?-1:deadline.ElapsedMilliseconds-currentStart)+",\"host_observed\":"+(host!=null?"true":"false")+",\"owned_processes_ended\":true}");
                            return 0;
                        }
                        if(helper.ExitCode!=0 || !state.Contains("phase: complete") || !confirmed) return 31;
                        File.WriteAllText(args[2],"{"+(publicUpdate?"\"exit_code\":0,":"")+"\"helper_exit_code\":0,\"questions\":"+answered+",\"confirmed\":true}");
                        return 0;
                    }
                } catch(IOException) { }
                if(helper!=null && helper.HasExited) throw new InvalidOperationException("legacy helper ended before setup completion: "+helper.ExitCode);
                Thread.Sleep(50);
            }
            throw new InvalidOperationException("legacy direct flow timeout at "+last);
        } finally {
            if(publicUpdate) File.WriteAllText(args[2]+".error.txt",OwnConsoleTail(),new UTF8Encoding(false,false));
            if(!File.Exists(args[2])) File.WriteAllText(args[2],"step="+last+"; confirmed="+confirmed+"; helper="+(helper==null?"absent":helper.HasExited?helper.ExitCode.ToString():"running")+"\n"+OwnConsoleTail(),new UTF8Encoding(false,false));
            if(helper!=null) { if(!helper.HasExited) helper.Kill(); helper.Dispose(); }
            if(host!=null) host.Dispose();
        }
    }
    static string PlainPath(string value) { return Path.GetFullPath(value.StartsWith(@"\\?\")?value.Substring(4):value); }
    static void WaitPrivateExit(string executable, Process host) {
        var waiting=Stopwatch.StartNew(); var pids=new uint[128];
        while(waiting.ElapsedMilliseconds<10000) {
            bool unlocked=false;
            try { using(File.Open(executable,FileMode.Open,FileAccess.Write,FileShare.ReadWrite|FileShare.Delete)) { unlocked=true; } } catch(IOException) { } catch(UnauthorizedAccessException) { }
            uint count=GetConsoleProcessList(pids,(uint)pids.Length);
            if(unlocked && count==1 && pids[0]==Process.GetCurrentProcess().Id && (host==null || host.HasExited)) return;
            Thread.Sleep(50);
        }
        throw new InvalidOperationException("owned updater or host remained after interruption");
    }
    // The checks of this driver itself: the verdicts of Watch and the exact screen text.
    static int CheckDriver(string result) {
        var seen=new StringBuilder(); string self=Process.GetCurrentProcess().MainModule.FileName;
        foreach(string kind in new[] {"idle","busy","short"}) {
            var start=new ProcessStartInfo(self,"child "+kind); start.UseShellExecute=false;
            using(var child=Process.Start(start)) {
                try {
                    var watch=new Watch(child,null,kind=="idle" ? 2000 : 60000,kind=="busy" ? 4000 : 60000);
                    while(watch.Working()) Thread.Sleep(50);
                    seen.Append(kind+"="+watch.Verdict()+"\n");
                } finally { if(!child.HasExited) { child.Kill(); child.WaitForExit(); } }
            }
        }
        // The text ends exactly at the cursor, with nothing from beyond the buffer.
        Console.Write("\n[1/4] question\n > ");
        int wrong=0;
        for(int i=0;i<2000;i++) {
            string text=OwnConsoleTail(); ScreenInfo info;
            using(var output=CreateFile("CONOUT$",0x80000000,3,IntPtr.Zero,3,0,IntPtr.Zero)) GetConsoleScreenBufferInfo(output,out info);
            if(text.Length!=Math.Min(info.Cursor.Y*info.Size.X+info.Cursor.X,12000) || !text.TrimEnd().EndsWith(">")) wrong++;
        }
        seen.Append("wrong_screens="+wrong+"\n");
        File.WriteAllText(result,seen.ToString());
        return 0;
    }
    public static int Main(string[] args) {
        if(args.Length==2 && args[0]=="check-driver") return CheckDriver(args[1]);
        if(args.Length==2 && args[0]=="child") {
            if(args[1]=="idle") Thread.Sleep(60000);
            if(args[1]=="busy") { var busy=Stopwatch.StartNew(); while(busy.ElapsedMilliseconds<60000) { } }
            return 0;
        }
        Process child=null; int observedControls=0;
        try {
            if(args.Length==4 && args[3]=="ctrl-c-inherited") {
                if(!SetConsoleCtrlHandler(IntPtr.Zero,true)) return 21;
                // Reproduce a native launcher that disables Ctrl+C in its children.
                var inherited=new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName,
                    "\""+args[0]+"\" \""+args[1]+"\" \""+args[2]+"\" ctrl-c");
                inherited.UseShellExecute=false;
                child=Process.Start(inherited);
                if(!child.WaitForExit(30000)) return 23;
                return child.ExitCode;
            }
            bool project=args.Length==7 && (args[3]=="connection-loss" || args[3]=="project-quick");
            bool review=args.Length==4 && args[3]=="review-all";
            bool quick=args.Length==4 && (args[3]=="user-quick-ko" || args[3]=="user-quick-en");
            bool resumeUser=args.Length==4 && args[3]=="user-resume";
            bool publicUpdate=(args.Length==4 && args[3]=="public-update") || (args.Length==5 && args[3]=="public-update-npm");
            bool legacy=args.Length==4 && (args[3]=="legacy-direct" || args[3]=="legacy-cancel" || args[3]=="legacy-deadline"
                || args[3]=="legacy-parent-exit" || args[3]=="legacy-parent-apply" || args[3]=="legacy-slow" || args[3]=="legacy-late-slow");
            bool resumeUpdate=args.Length==4 && args[3]=="update-resume";
            if(args.Length!=4 && !project && !publicUpdate) return 20;
            // Git Bash can pass an ignored Ctrl+C attribute even into a new console.
            // Enable the requested input before creating the product child; protect only this driver.
            if(!SetConsoleCtrlHandler(IntPtr.Zero,false)) return 21;
            Console.CancelKeyPress += delegate(object sender, ConsoleCancelEventArgs e) { e.Cancel=true; Interlocked.Increment(ref observedControls); };
            using(var input=CreateFile("CONIN$",0xC0000000,3,IntPtr.Zero,3,0,IntPtr.Zero))
            using(var output=CreateFile("CONOUT$",0xC0000000,3,IntPtr.Zero,3,0,IntPtr.Zero)) {
                if(input.IsInvalid || output.IsInvalid || !SetHandleInformation(input,1,1) || !SetHandleInformation(output,1,1)
                    || !SetStdHandle(-10,input) || !SetStdHandle(-12,output)) return 21;
                string command=publicUpdate ? (args.Length==5 ? "\""+args[4]+"\" " : "")+"update --channel test --user-root \""+args[1]+"\"" : legacy ? "update --channel test --user-root \""+args[1]+"\"" : resumeUpdate
                    ? "update --interactive --user-root \""+args[1]+"\"" : project
                    ? "setup --target \""+args[4]+"\""+(args[5]=="-" ? "" : " --capabilities \""+args[5]+"\"")+" --interactive --user-root \""+args[1]+"\""
                    : "setup --scope user "+(resumeUser ? "--resume " : review || quick ? "" : "--section usage ")+"--interactive --user-root \""+args[1]+"\"";
                var start=new ProcessStartInfo(args[0],command);
                start.UseShellExecute=false;
                if(!review && !legacy && !resumeUpdate && !quick && !resumeUser && !publicUpdate) start.EnvironmentVariables["PATH"]=Path.Combine(args[1],"no-external-tools");
                start.EnvironmentVariables["CODEX_HOME"]=Path.Combine(args[1],"codex-home");
                child=Process.Start(start);
                if(legacy) return LegacyDirect(child,input,args);
                if(publicUpdate) return args.Length==4 ? LegacyDirect(child,input,args,true) : ReviewAll(child,input,args,true,null,true);
                if(resumeUpdate) return ReviewAll(child,input,args,true);
                if(project) return ProjectFlow(child,input,args);
                if(quick) return ReviewAll(child,input,args,false,args[3].EndsWith("-ko") ? "ko" : "en");
                if(resumeUser) return ReviewAll(child,input,args,true);
                if(review) return ReviewAll(child,input,args);
                string progress=Path.Combine(args[1],".hive/config/setup-progress/user.yml");
                WaitStep(child,progress,"user-language"); Send(input,"1\r");
                WaitStep(child,progress,"usage-monitor-enabled"); Thread.Sleep(100);
                if(args[3].StartsWith("kill-at-")) {
                    KillAtStep(child,input,progress,args[3].Substring("kill-at-".Length));
                    File.WriteAllText(args[2],"{\"exit_code\":"+child.ExitCode+"}");
                    return 0;
                }
                if(args[3]=="ctrl-c") { if(!GenerateConsoleCtrlEvent(0,0)) return 22; }
                else if(args[3]=="eof") { Send(input,new string((char)26,1)+"\r"); }
                else return 26;
                if(!child.WaitForExit(10000)) {
                    File.WriteAllText(args[2]+".error.txt","CLI did not exit after "+args[3]+"; controls observed="+observedControls+"\n"+OwnConsoleTail(),new UTF8Encoding(false,false));
                    return 23;
                }
                File.WriteAllText(args[2],"{\"exit_code\":"+child.ExitCode+",\"control_events\":"+observedControls+"}");
                return child.ExitCode==0 ? 24 : 0;
            }
        } catch(Exception e) {
            if(args.Length>=3) File.AppendAllText(args[2]+".error.txt","\n"+e.ToString()+"\n"+OwnConsoleTail(),new UTF8Encoding(false,false));
            Console.Error.WriteLine(e.Message); return 25;
        }
        finally { if(child!=null && !child.HasExited) { child.Kill(); child.WaitForExit(); } }
    }
}
'''


def compile_console_fixture(work_root):
    """Only the fixed compiler process sees its real runtime directory, never Hive."""
    source = work_root / "console.cs"
    helper = work_root / "console.exe"
    source.write_text(FIXTURE, encoding="utf-8")
    system = Path(os.environ.get("HIVE_TEST_CONSOLE_SYSTEM_ROOT", os.environ["SystemRoot"]))
    framework = system / "Microsoft.NET/Framework64/v4.0.30319"
    compiler = framework / "csc.exe"
    result = subprocess.run(
        [str(compiler), "/nologo", "/noconfig", "/target:exe", f"/out:{helper}",
         f"/reference:{framework / 'System.dll'}", str(source)],
        env={**os.environ, "SystemRoot":str(system), "WINDIR":str(system)},
        capture_output=True, text=True, timeout=30, creationflags=subprocess.CREATE_NO_WINDOW,
    )
    if result.returncode:
        raise AssertionError((result.stdout, result.stderr))
    return helper


# The driver ends by itself first: a stuck setup after 30 idle seconds, a slow one after 120.
DRIVER_LIMIT = 240


def driver_report(result_path, *texts):
    """What the driver saw, so a failure tells a slow setup from a stuck one."""
    error_path = Path(str(result_path) + ".error.txt")
    detail = error_path.read_text(encoding="utf-8", errors="replace") if error_path.exists() else "no driver report"
    return "\n".join([*(text for text in texts if text), detail])


@unittest.skipUnless(os.name == "nt", "native Ctrl-C regression requires a private Windows console")
class SetupConsoleInterruptConformance(Phase1CliTestCase):
    def test_the_driver_tells_slow_from_stuck_and_reads_only_the_screen(self):
        helper = compile_console_fixture(self.work_root)
        result_path = self.work_root / "driver.txt"
        startup = subprocess.STARTUPINFO()
        startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = subprocess.SW_HIDE
        result = subprocess.run([str(helper), "check-driver", str(result_path)], timeout=DRIVER_LIMIT,
            creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=startup)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(result_path.read_text().split(), ["idle=stuck", "busy=slow", "short=ended", "wrong_screens=0"])

    def test_multiple_manifests_and_absent_host_complete_without_claiming_runtime_support(self):
        helper = compile_console_fixture(self.work_root)
        target = self.work_root / "mixed-project"
        target.mkdir()
        originals = {"package.json": b'{"name":"synthetic-js"}\n',
            "Cargo.toml": b'[package]\nname="synthetic-rust"\nversion="1.0.0"\n',
            "README.txt": b'Preserve the original note.\r\n'}
        for name, content in originals.items():
            (target / name).write_bytes(content)
        result_path = self.work_root / "project-console.json"
        startup = subprocess.STARTUPINFO()
        startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = subprocess.SW_HIDE
        result = subprocess.run([str(helper), str(self.hive_binary), str(self.setup_user_root), str(result_path),
            "project-quick", str(target), "-", "multi-manifest"], capture_output=True, text=True, timeout=DRIVER_LIMIT,
            creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=startup)
        self.assertEqual(result.returncode, 0, driver_report(result_path, result.stdout, result.stderr))
        self.assertEqual(json.loads(result_path.read_text())["exit_code"], 0)
        answers = read_yaml(target / ".hive/setup-answers.yml")
        self.assertEqual(answers["project_name"], "multi-manifest")
        self.assertEqual(answers["project_kind"], "coding")
        self.assertEqual(answers["persistent_roles"], [])
        self.assertEqual(answers["approved_fallback_hooks"], [])
        capabilities = read_yaml(target / ".hive/config/capability-resolution.yml")
        self.assertEqual(capabilities["host_version"], "unverified")
        self.assertTrue(all(value=="unverified" for value in capabilities["capabilities"].values()))
        for name, content in originals.items():
            self.assertEqual((target / name).read_bytes(), content)
        capability_input = self.work_root / "stored-capabilities.json"
        capability_input.write_text(json.dumps(capabilities), encoding="utf-8")
        checked, outcome = self.invoke_setup(target, answers=target / ".hive/setup-answers.yml",
            capabilities=capability_input, mode="--validate")
        self.assertEqual(checked.returncode, 0, outcome)

    def test_full_review_in_both_languages_keeps_choices_and_validates_file_results(self):
        from tests.conformance.integration.test_project_lifecycle import ProjectLifecycleConformance
        helper = compile_console_fixture(self.work_root)
        for language in ("ko", "en"):
            with self.subTest(language=language):
                area = self.work_root / language
                area.mkdir()
                root = area / "user"
                root.mkdir()
                (root / "README.txt").write_bytes(b"Keep the user note.\r\n")
                fake = ProjectLifecycleConformance()
                fake.work_root = area
                fake.fake_bin = area / "fake-bin"
                fake.fake_bin.mkdir()
                fake.host_log = area / "host-calls.jsonl"
                fake._write_fake_host("codex")
                # New enough for every Hive feature, so no host update question follows (OV170-248).
                program = fake.fake_bin / "codex.py"
                body = program.read_text(encoding="utf-8")
                self.assertIn("codex-cli 0.145.0", body)
                program.write_text(body.replace("codex-cli 0.145.0", "codex-cli 0.147.0"), encoding="utf-8")
                environment = {**os.environ, "PATH":str(fake.fake_bin), "HIVE_TEST_HOST_LOG":str(fake.host_log), "HIVE_TEST_USER_ROOT":str(root)}
                answers = area / "answers.json"
                answers.write_text(json.dumps({"schema_version":1,"kind":"hive.setup-answer-patch",
                    "answers":{"interface_language":language,"selected_hosts":["codex"]}}), encoding="utf-8")
                command = [str(self.hive_binary), "setup", "--scope", "user", "--user-root", str(root),
                    "--answers", str(answers), "--input-channel", "agent", "--apply", "--output", "json"]
                seeded = subprocess.run(command, env=environment, capture_output=True, text=True, timeout=40)
                self.assertEqual(seeded.returncode, 0, seeded.stdout)
                config = root / ".hive/config/user-setup.yml"
                before = read_yaml(config)
                result_path = area / "review.json"
                startup = subprocess.STARTUPINFO()
                startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
                startup.wShowWindow = subprocess.SW_HIDE
                reviewed = subprocess.run([str(helper),str(self.hive_binary),str(root),str(result_path),"review-all"],
                    env=environment, capture_output=True, text=True, timeout=DRIVER_LIMIT,
                    creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=startup)
                self.assertEqual(reviewed.returncode, 0, driver_report(result_path, reviewed.stdout, reviewed.stderr))
                receipt = json.loads(result_path.read_text())
                self.assertTrue(receipt["confirmed"])
                self.assertGreater(receipt["questions"], 6)
                after = read_yaml(config)
                self.assertEqual({k:v for k,v in after.items() if k!="preference_decisions"},
                    {k:v for k,v in before.items() if k!="preference_decisions"})
                self.assertEqual((root / "README.txt").read_bytes(), b"Keep the user note.\r\n")
                saved = config.read_bytes()
                command[command.index("--apply")] = "--validate"
                validated = subprocess.run(command, env=environment, capture_output=True, text=True, timeout=40)
                self.assertEqual(validated.returncode, 0, validated.stdout)
                self.assertEqual(config.read_bytes(), saved)

    def test_ctrl_c_is_not_a_negative_answer_and_saved_choices_resume(self):
        self.check_interruption("ctrl-c")

    def test_ctrl_c_remains_deliverable_after_an_ignoring_native_launcher(self):
        self.check_interruption("ctrl-c-inherited")

    def test_eof_is_not_a_negative_answer_and_saved_choices_resume(self):
        self.check_interruption("eof")

    def test_same_file_after_ctrl_c_keeps_the_recorded_terminal_language(self):
        from tests.conformance.integration.test_project_lifecycle import ProjectLifecycleConformance
        root, progress_path = self.check_interruption("ctrl-c")
        progress = read_yaml(progress_path)
        original = progress["answers"]["preference_decisions"]["/interface_language"]
        self.assertEqual(original["input_channel"], "terminal")
        answers = self.work_root / "same-draft.json"
        answers.write_text(json.dumps(progress["answers"]), encoding="utf-8")
        fake = ProjectLifecycleConformance()
        fake.work_root = self.work_root
        fake.fake_bin = self.work_root / "fake-codex"
        fake.fake_bin.mkdir()
        fake.host_log = self.work_root / "fake-codex-calls.jsonl"
        fake._write_fake_host("codex")
        result = subprocess.run([str(self.hive_binary), "setup", "--scope", "user", "--user-root", str(root),
            "--answers", str(answers), "--input-channel", "agent", "--apply", "--summary", "--output", "json"],
            input="", capture_output=True, text=True, encoding="utf-8", timeout=40,
            env={**os.environ, "PATH": str(fake.fake_bin), "HIVE_TEST_HOST_LOG": str(fake.host_log), "HIVE_TEST_USER_ROOT": str(root)})
        self.assertEqual(result.returncode, 0, (result.stdout, result.stderr))
        self.assertTrue(json.loads(result.stdout)["data"]["completion_verified"])
        saved = read_yaml(root / ".hive/config/user-setup.yml")
        self.assertEqual(saved["preference_decisions"]["/interface_language"], original)
        self.assertEqual(read_yaml(progress_path)["operation_id"], progress["operation_id"])

    def test_a_setup_killed_at_a_tool_threshold_never_breaks_the_next_answers_file(self):
        """OV170-359: the draft held an empty tool entry, and the next apply read it as answers."""
        helper = compile_console_fixture(self.work_root)
        for step in ("usage-host-five-hour-threshold", "usage-host-weekly-threshold"):
            with self.subTest(step=step):
                area = self.work_root / step
                root = area / "user"
                root.mkdir(parents=True)
                result_path = area / "result.json"
                startup = subprocess.STARTUPINFO()
                startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
                startup.wShowWindow = subprocess.SW_HIDE
                killed = subprocess.run(
                    [str(helper), str(self.hive_binary), str(root), str(result_path), f"kill-at-{step}"],
                    capture_output=True, text=True, timeout=DRIVER_LIMIT,
                    creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=startup)
                self.assertEqual(killed.returncode, 0, driver_report(result_path, killed.stdout, killed.stderr))
                draft = root / ".hive/config/setup-progress/user.yml"
                before = draft.read_bytes()
                answers = area / "answers.json"
                answers.write_text(json.dumps({"schema_version": 1, "kind": "hive.setup-answer-patch",
                    "answers": {"interface_language": "ko", "selected_hosts": ["codex"]}}), encoding="utf-8")
                applied = subprocess.run(
                    [str(self.hive_binary), "setup", "--scope", "user", "--user-root", str(root),
                     "--answers", str(answers), "--apply", "--output", "json"],
                    stdin=subprocess.DEVNULL, capture_output=True, text=True, encoding="utf-8", timeout=40,
                    env={**os.environ, "PATH": str(root / "no-external-tools")})
                self.assertNotIn("required property", applied.stdout)
                outcome = json.loads(applied.stdout)
                self.assertEqual(outcome["code"], "hive.user-setup-conflict", outcome)
                self.assertIn("resume the saved operation first", outcome["data"]["diagnostic"]["original_message"])
                self.assertEqual(draft.read_bytes(), before)
                self.assertFalse((root / ".hive/config/user-setup.yml").exists())

    def check_interruption(self, kind):
        helper = compile_console_fixture(self.work_root)
        root = self.work_root / "signal-user"
        root.mkdir()
        result_path = self.work_root / "result.json"
        startup = subprocess.STARTUPINFO()
        startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = subprocess.SW_HIDE
        result = subprocess.run(
            [str(helper), str(self.hive_binary), str(root), str(result_path), kind],
            capture_output=True, text=True, timeout=45,
            creationflags=subprocess.CREATE_NEW_CONSOLE, startupinfo=startup,
        )
        error_path = Path(str(result_path) + ".error.txt")
        detail = error_path.read_text(encoding="utf-8", errors="replace") if error_path.exists() else ""
        self.assertEqual(result.returncode, 0, result.stderr + "\n" + detail)
        self.assertNotEqual(json.loads(result_path.read_text())["exit_code"], 0)
        if kind == "eof":
            self.assertEqual(json.loads(result_path.read_text())["exit_code"], 2)
        progress_path = root / ".hive/config/setup-progress/user.yml"
        progress = read_yaml(progress_path)
        self.assertEqual(progress["answers"]["interface_language"], "ko")
        self.assertNotIn("usage-monitor-enabled", progress["answered_questions"])
        self.assertFalse((root / ".hive/config/user-setup.yml").exists())
        resumed = subprocess.run(
            [str(self.hive_binary), "setup", "--scope", "user", "--resume", "--non-interactive",
             "--user-root", str(root), "--output", "json"],
            stdin=subprocess.DEVNULL, capture_output=True, text=True, encoding="utf-8", timeout=15,
            env={**os.environ, "PATH":str(root / "no-external-tools")},
        )
        self.assertEqual(resumed.returncode, 2, resumed.stderr)
        self.assertEqual(json.loads(resumed.stdout)["status"], "needs-input")
        self.assertEqual(read_yaml(progress_path)["answers"]["interface_language"], "ko")
        self.assertNotIn("usage-monitor-enabled", read_yaml(progress_path)["answered_questions"])
        return root, progress_path


if __name__ == "__main__":
    unittest.main()
