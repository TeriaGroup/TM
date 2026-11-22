using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;

namespace TM.Hardware {
    internal sealed class DieProbe {
        public string device,state;
        public int error;
        public long sampled_ms;
        public double?[] points=new double?[6];
    }
    // The signed Nvidia module accepts a PCI function and returns fixed, typed temperature
    // blocks. Both the instance ID and address come from the service's own PnP inventory.
    internal sealed class NvidiaThermals : IDisposable {
        const string DisplayClass="{4d36e968-e325-11ce-bfc1-08002be10318}";
        const uint PresentDisplay=0x300; // CM_GETIDLIST_FILTER_CLASS | CM_GETIDLIST_FILTER_PRESENT
        const uint BusNumber=22, Address=29; // CM_DRP_BUSNUMBER / CM_DRP_ADDRESS
        [DllImport("cfgmgr32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)]
        static extern uint CM_Get_Device_ID_List_SizeW(out uint n,string filter,uint flags);
        [DllImport("cfgmgr32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)]
        static extern uint CM_Get_Device_ID_ListW(string filter,[Out] char[] ids,uint n,uint flags);
        [DllImport("cfgmgr32.dll",CharSet=CharSet.Unicode,ExactSpelling=true)]
        static extern uint CM_Locate_DevNodeW(out uint node,string id,uint flags);
        [DllImport("cfgmgr32.dll",ExactSpelling=true)]
        static extern uint CM_Get_DevNode_Registry_PropertyW(uint node,uint key,out uint type,out uint value,ref uint bytes,uint flags);

        internal sealed class Board {
            internal string Id;
            internal uint Bus,Device,Function;
        }
        static bool Number(uint node,uint key,out uint value) {
            uint type,bytes=4;
            return CM_Get_DevNode_Registry_PropertyW(node,key,out type,out value,ref bytes,0)==0 && type==4 && bytes==4;
        }
        static Board Locate(string id) {
            uint node,bus,address;
            if(!id.StartsWith(@"PCI\",StringComparison.OrdinalIgnoreCase) ||
                CM_Locate_DevNodeW(out node,id,0)!=0 || !Number(node,BusNumber,out bus) ||
                !Number(node,Address,out address) || bus>255 || address>>16>31 || (address&65535)>7) return null;
            return new Board{Id=id,Bus=bus,Device=address>>16,Function=address&65535};
        }
        internal static IEnumerable<Board> Boards() {
            uint n;
            if(CM_Get_Device_ID_List_SizeW(out n,DisplayClass,PresentDisplay)!=0 || n<2 || n>65536) return new Board[0];
            var ids=new char[n];
            if(CM_Get_Device_ID_ListW(DisplayClass,ids,n,PresentDisplay)!=0) return new Board[0];
            return new string(ids).Split(new[]{'\0'},StringSplitOptions.RemoveEmptyEntries)
                .Select(Locate).Where(b=>b!=null)
                .GroupBy(b=>(b.Bus<<8)|(b.Device<<3)|b.Function)
                .Where(g=>g.Count()==1).Select(g=>g.First())
                .Where(b=>b.Id.StartsWith(@"PCI\VEN_10DE&",StringComparison.OrdinalIgnoreCase)).Take(32);
        }
        internal delegate IDieReader OpenReader(out string state,out int error);
        IDieReader module;
        readonly object gate=new object();
        DateTime retry;
        string openState="unavailable";
        int openError;
        static void Add(Frame f,string id,string key,double value) {
            if(f.channels.Count<384)
                f.channels.Add(new Channel{owner="nvidia-thermal",device=id,name="",key=key,unit="C",value=value});
        }
        internal static void Decode(Frame f,string id,long[] die,long[] chips) {
            Decode(f,id,new ThermalRead{Values=die},chips,SensorWire.Now);
        }
        static void Decode(Frame f,string id,ThermalRead die,long[] chips,long sampled) {
            var result=new DieProbe{device=id,error=die.Error,sampled_ms=sampled,state=
                die.Error==5?"access-denied":die.Error==50?"unsupported":
                Lost(die.Error)?"device-lost":die.Error!=0?"read-failed":"short-read"};
            f.hotspots.Add(result);
            // PawnIO.Modules 0.2.11 / Nvidia.p: validity flag and unsigned Q8.8.
            if(die.Error==0 && die.Values!=null && die.Values.Length==6) {
                double? hottest=null;
                var points=new List<Channel>();
                for(int i=0;i<die.Values.Length;++i) {
                    uint raw=unchecked((uint)die.Values[i]);
                    double c=(raw&65535)/256.0;
                    if((raw&(1u<<30))==0 || c>200) continue;
                    result.points[i]=c;
                    hottest=Math.Max(hottest??c,c);
                    points.Add(new Channel{owner="nvidia-thermal",device=id,name="",key="die-"+(i+1),unit="C",value=c});
                }
                // Nvidia.p identifies channel zero as Hot Spot; other channels are separate measurements.
                if(result.points[0].HasValue) Add(f,id,"hotspot",result.points[0].Value);
                result.state=result.points[0].HasValue?"measured":hottest.HasValue?"no-primary":"no-valid-points";
                f.channels.AddRange(points.Take(Math.Max(0,384-f.channels.Count)));
            }
            if(chips==null || chips.Length!=50 || chips[1]!=48) return;
            for(int i=0;i<48;++i) {
                int c=unchecked((int)chips[i+2]); // INT32_MIN is absent, including holes between chips.
                if(c>=-80 && c<=200) Add(f,id,"chip-"+(i+1),c);
            }
        }
        static bool Lost(int error){return error==6 || error==1167;}
        internal static Frame ReadBoard(IDieReader reader,Board b,Func<Board,bool> stillPresent,out bool lost,bool includeMemory=true) {
            long sampled=SensorWire.Now;
            ThermalRead die,mem=new ThermalRead();
            try{die=reader.Die(b);}catch(Exception){die=new ThermalRead{Error=31};}
            if(includeMemory)try{mem=reader.Memory(b);}catch(Exception){mem=new ThermalRead{Error=31};}
            lost=Lost(die.Error)||Lost(mem.Error);
            if(!stillPresent(b))return null;
            var f=new Frame();
            Decode(f,b.Id,die,mem.Error==0?mem.Values:null,sampled);
            return f;
        }
        static bool StillPresent(Board b){
            var current=Locate(b.Id);
            return current!=null && current.Bus==b.Bus && current.Device==b.Device && current.Function==b.Function;
        }
        internal static void PublishBoards(Frame f,IEnumerable<KeyValuePair<string,Frame>> boards) {
            var details=new List<Channel>();
            foreach(var board in boards) {
                f.nvidia_probed.Add(board.Key);
                f.hotspots.AddRange(board.Value.hotspots);
                foreach(var c in board.Value.channels) {
                    if(c.key=="hotspot") {
                        if(f.channels.Count<384) f.channels.Add(c);
                    } else details.Add(c);
                }
            }
            // Preserve each primary hotspot ahead of optional channel details for older readers.
            f.channels.AddRange(details.Take(Math.Max(0,384-f.channels.Count)));
        }
        internal void Read(Frame f,bool includeMemory) {
            lock(gate) {
                try { ReadBoards(f,Boards().ToArray(),StillPresent,NvidiaModule.Open,DateTime.UtcNow,includeMemory); }
                catch(Exception) { f.nvidia="read-failed"; }
            }
        }
        internal void ReadBoards(Frame f,Board[] boards,Func<Board,bool> current,OpenReader open,DateTime at,bool includeMemory) {
            if(boards.Length==0){f.nvidia="no-matching-board";return;}
            if(module==null && at>=retry) {
                retry=at.AddSeconds(5);
                module=open(out openState,out openError);
            }
            f.nvidia=openState; f.nvidia_error=openError;
            if(module==null)return;
            bool reopen=false;
            var readings=new List<KeyValuePair<string,Frame>>();
            foreach(var b in boards) {
                try {
                    bool lost;
                    var board=ReadBoard(module,b,current,out lost,includeMemory);
                    reopen|=lost;
                    if(board!=null)readings.Add(new KeyValuePair<string,Frame>(b.Id,board));
                } catch(Exception) { /* Unplugging this adapter must not discard the others. */ }
            }
            PublishBoards(f,readings);
            if(reopen){Reset();retry=at.AddSeconds(1);openState="open-failed";openError=6;}
        }
        void Reset() { if(module!=null){module.Dispose();module=null;} retry=DateTime.MinValue; }
        public void Dispose() { lock(gate) Reset(); }
    }
}
