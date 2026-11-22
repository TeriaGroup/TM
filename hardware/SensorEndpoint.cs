using System;
using System.IO;
using System.IO.MemoryMappedFiles;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Threading;

namespace TM.Hardware {
    // One writer, read-only snapshots, a fixed refresh event. No caller-supplied device or operation.
    internal static class SensorEndpoint {
        static EventWaitHandle Notification(string name,SecurityIdentifier owner,SecurityIdentifier readers) {
            var rules=new EventWaitHandleSecurity();
            rules.SetAccessRuleProtection(true,false);
            rules.AddAccessRule(new EventWaitHandleAccessRule(owner,EventWaitHandleRights.FullControl,AccessControlType.Allow));
            rules.AddAccessRule(new EventWaitHandleAccessRule(readers,EventWaitHandleRights.Synchronize,AccessControlType.Allow));
            try {
                bool created;
                var notice=new EventWaitHandle(false,EventResetMode.AutoReset,name+".Published",out created,rules);
                if(created)return notice;
                notice.Dispose();
            } catch(UnauthorizedAccessException){} catch(WaitHandleCannotBeOpenedException){}
            return null; // Readers also poll the committed sequence.
        }
        internal static void Run(string name,bool service,WaitHandle stop,Func<bool> alive,Func<Frame> read) {
            var owner=service ? new SecurityIdentifier(WellKnownSidType.LocalSystemSid,null) : WindowsIdentity.GetCurrent().User;
            var readers=service ? new SecurityIdentifier(WellKnownSidType.InteractiveSid,null) : owner;
            var ms=new MemoryMappedFileSecurity();
            ms.SetAccessRuleProtection(true,false);
            ms.AddAccessRule(new AccessRule<MemoryMappedFileRights>(owner,MemoryMappedFileRights.FullControl,AccessControlType.Allow));
            ms.AddAccessRule(new AccessRule<MemoryMappedFileRights>(readers,MemoryMappedFileRights.Read,AccessControlType.Allow));
            var es=new EventWaitHandleSecurity();
            es.SetAccessRuleProtection(true,false);
            es.AddAccessRule(new EventWaitHandleAccessRule(owner,EventWaitHandleRights.FullControl,AccessControlType.Allow));
            es.AddAccessRule(new EventWaitHandleAccessRule(readers,EventWaitHandleRights.Modify,AccessControlType.Allow));
            bool created;
            using(var map=MemoryMappedFile.CreateNew(name,SensorWire.Capacity,MemoryMappedFileAccess.ReadWrite,MemoryMappedFileOptions.None,ms,HandleInheritability.None))
            using(var view=map.CreateViewAccessor())
            using(var ping=new EventWaitHandle(false,EventResetMode.AutoReset,name+".Refresh",out created,es))
            using(var notice=Notification(name,owner,readers)) {
                if(!created)return;
                var handles=new WaitHandle[]{stop,ping};
                int seq=0;
                while(alive()) {
                    int hit=WaitHandle.WaitAny(handles,1500);
                    if(hit==0)break;
                    if(hit!=1)continue;
                    SensorWire.Publish(view,notice,ref seq,read());
                    if(stop.WaitOne(450))break;
                }
            }
        }
    }
}
