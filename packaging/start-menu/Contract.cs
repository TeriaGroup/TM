using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.IO;
using System.Linq;

namespace TM.Setup {
    internal static class Contract {
        static void Require(bool v){if(!v)throw new InvalidOperationException("Start menu routing contract failed.");}
        static void Main() {
            const string pf=@"P:\Program Files",sys=@"W:\Windows\System32";
            var tm=Path.Combine(pf,@"TM Task Manager\task-manager.exe");var native=Path.Combine(sys,"Taskmgr.exe");
            var calls=new List<string>();
            Launcher.Open(pf,sys,p=>p==tm,calls.Add);Require(calls.SequenceEqual(new[]{tm}));
            calls.Clear();Launcher.Open(pf,sys,p=>false,calls.Add);Require(calls.SequenceEqual(new[]{native}));
            calls.Clear();Launcher.Open(pf,sys,p=>true,p=>{calls.Add(p);if(p==tm)throw new Win32Exception(2);});
            Require(calls.SequenceEqual(new[]{tm,native}));
            calls.Clear();try{Launcher.Open(pf,sys,p=>true,p=>{calls.Add(p);throw new Win32Exception(1223);});Require(false);}
            catch(Win32Exception e){Require(e.NativeErrorCode==1223 && calls.SequenceEqual(new[]{tm}));}
            calls.Clear();Launcher.Open("",sys,p=>true,calls.Add);Require(calls.SequenceEqual(new[]{native}));
            calls.Clear();var owned=new List<Guid>();string package=Path.Combine(pf,@"TM Task Manager\setup\TM-StartMenu.msi");
            try{Configure.Apply(true,owned,true,package,calls.Add);Require(false);}catch(IOException){Require(calls.Count==0);}
            Configure.Apply(false,owned,false,package,calls.Add);Require(calls.Count==0);
            Configure.Apply(true,owned,false,package,calls.Add);Require(calls.Single()=="/i \""+package+"\" TM_APPLY=1 /qb /norestart");
            owned.Add(Guid.NewGuid());calls.Clear();Configure.Apply(false,owned,true,package,calls.Add);
            Require(calls.Single()=="/x "+owned[0].ToString("B")+" /qb /norestart");
            Console.WriteLine("Start menu: installed TM, missing/removed TM, fixed native fallback, cancellation OK.");
        }
    }
}
