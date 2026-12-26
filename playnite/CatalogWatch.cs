// playnite.json が書き変わったかを見る。Playnite を開いたままでも、Ludifolio で変えたことを並べるため。
// Playnite の部品を使わない（Playnite がなくてもテストできるように）
using System;
using System.IO;

namespace Ludifolio.Playnite
{
    public sealed class CatalogWatch
    {
        /// <summary>前に見たときの、ファイルの日時</summary>
        private DateTime seen;

        /// <summary>もう写したファイルの日時</summary>
        private DateTime done;

        /// <summary>
        /// 写すときが来たか。写したときから書き変わっていて、前に見たときからは変わっていないときだけ
        /// （表紙を取っている間など、続けて書き変わるたびに写さない）。at はファイルの日時で、写したら Done に渡す
        /// </summary>
        public bool Look(string file, out DateTime at)
        {
            at = File.GetLastWriteTimeUtc(file);
            var settled = at == seen;
            seen = at;
            return settled && at != done;
        }

        public void Done(DateTime at)
        {
            done = at;
        }
    }
}
