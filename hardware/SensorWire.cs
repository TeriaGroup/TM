using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO.MemoryMappedFiles;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;

namespace TM.Hardware {
    internal sealed class Channel {
        public string owner,device,name,key,unit;
        public double value;
    }
    internal sealed class Dump { public string slot,hex; }
    internal sealed class Frame {
        public int version=1;
        public long stamp,inventory_stamp,memory_sample_ms;
        public string mode,memory,nvidia;
        public int nvidia_error;
        public List<DieProbe> hotspots=new List<DieProbe>();
        public List<string> nvidia_probed=new List<string>();
        public List<Channel> channels=new List<Channel>();
        public List<Dump> spd=new List<Dump>();
    }
    internal static class SensorWire {
        internal const int Capacity=128*1024;
        internal static long Now {get{return (DateTime.UtcNow.Ticks-621355968000000000L)/10000;}}
        internal static long MonoMs {
            get {
                long t=Stopwatch.GetTimestamp(), f=Stopwatch.Frequency;
                return (t/f)*1000 + (t%f)*1000/f;
            }
        }
        internal static byte[] Encode(Frame frame) {
            var serializer=new JavaScriptSerializer{MaxJsonLength=1024*1024};
            while(true) {
                var bytes=Encoding.UTF8.GetBytes(serializer.Serialize(frame));
                if(bytes.Length<=Capacity-8)return bytes;
                if(frame.channels.Count>1) frame.channels.RemoveRange(frame.channels.Count/2,frame.channels.Count-frame.channels.Count/2);
                else if(frame.spd.Count>0){frame.spd=new List<Dump>();frame.memory="unavailable";}
                else return new byte[0];
            }
        }
        static readonly ConcurrentDictionary<string,long> ReadingSince=
            new ConcurrentDictionary<string,long>();
        internal static void MarkReadStart(string name) {
            ReadingSince[name]=MonoMs;
        }
        internal static void MarkReadEnd(string name) {
            long ignored;
            ReadingSince.TryRemove(name,out ignored);
        }
        internal static long InFlightMs(string name) {
            long started;
            return ReadingSince.TryGetValue(name,out started) ? Math.Max(0,MonoMs-started) : 0;
        }
    internal static void Publish(MemoryMappedViewAccessor view,EventWaitHandle notice,ref int sequence,ArraySegment<byte> bytes) {
            // Odd: being written. Even, nonzero: complete. Signal only after committing the body.
            if(sequence==-2)sequence=0;
            view.Write(0,++sequence);
            Thread.MemoryBarrier();
            view.Write(4,bytes.Count);
            view.WriteArray(8,bytes.Array,bytes.Offset,bytes.Count);
            Thread.MemoryBarrier();
            view.Write(0,++sequence);
            if(notice!=null)notice.Set();
        }
    }
}
