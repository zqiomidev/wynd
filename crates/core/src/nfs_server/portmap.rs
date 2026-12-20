//! Minimal PORTMAP v2 (rpcbind) responder on TCP/UDP 111.
//!
//! Linux `mount.nfs` looks up the MOUNT/NFS ports on 111 unless `port=` and
//! `mountport=` are passed explicitly. Serving the two TCP mappings here makes
//! plain `mount -t nfs server:/share /mnt` (proto=tcp) work on a LAN.
//! Binding 111 can fail (reserved port range, another rpcbind); that is
//! non-fatal because the generated mount command also carries explicit ports.

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};

const PORTMAP_PROG: u32 = 100000;
const NFS_PROG: u32 = 100003;
const MOUNT_PROG: u32 = 100005;
const IPPROTO_TCP: u32 = 6;
const VERSION: u32 = 2;

pub(crate) fn spawn(rt: &tokio::runtime::Runtime, nfs_port: u16) {
    rt.spawn(async move {
        if let Err(e) = serve_tcp(nfs_port).await {
            eprintln!("[wynd-nfs] portmap TCP 111 unavailable: {}", e);
        }
    });
    rt.spawn(async move {
        if let Err(e) = serve_udp(nfs_port).await {
            eprintln!("[wynd-nfs] portmap UDP 111 unavailable: {}", e);
        }
    });
}

async fn serve_tcp(nfs_port: u16) -> std::io::Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", 111)).await?;
    loop {
        let (stream, _) = listener.accept().await?;
        tokio::spawn(async move {
            let _ = handle_tcp_conn(stream, nfs_port).await;
        });
    }
}

async fn handle_tcp_conn(mut stream: TcpStream, nfs_port: u16) -> std::io::Result<()> {
    loop {
        let mut hdr = [0u8; 4];
        if stream.read_exact(&mut hdr).await.is_err() {
            return Ok(());
        }
        let word = u32::from_be_bytes(hdr);
        let last = word & 0x8000_0000 != 0;
        let len = (word & 0x7fff_ffff) as usize;
        if len > 8192 {
            return Ok(());
        }
        let mut buf = vec![0u8; len];
        stream.read_exact(&mut buf).await?;
        if !last {
            return Ok(());
        }
        if let Some(reply) = handle_call(&buf, nfs_port) {
            let mut out = Vec::with_capacity(4 + reply.len());
            out.extend_from_slice(&(0x8000_0000u32 | reply.len() as u32).to_be_bytes());
            out.extend_from_slice(&reply);
            stream.write_all(&out).await?;
        }
    }
}

async fn serve_udp(nfs_port: u16) -> std::io::Result<()> {
    let sock = UdpSocket::bind(("0.0.0.0", 111)).await?;
    let mut buf = [0u8; 2048];
    loop {
        let (n, peer) = sock.recv_from(&mut buf).await?;
        if let Some(reply) = handle_call(&buf[..n], nfs_port) {
            let _ = sock.send_to(&reply, peer).await;
        }
    }
}

fn take_u32(buf: &[u8], off: &mut usize) -> Option<u32> {
    if *off + 4 > buf.len() {
        return None;
    }
    let v = u32::from_be_bytes(buf[*off..*off + 4].try_into().ok()?);
    *off += 4;
    Some(v)
}

fn skip_opaque(buf: &[u8], off: &mut usize) -> Option<()> {
    let len = take_u32(buf, off)? as usize;
    let padded = (len + 3) & !3;
    if *off + padded > buf.len() {
        return None;
    }
    *off += padded;
    Some(())
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn accepted_header(xid: u32, accept_stat: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(24);
    push_u32(&mut out, xid);
    push_u32(&mut out, 1); // REPLY
    push_u32(&mut out, 0); // MSG_ACCEPTED
    push_u32(&mut out, 0); // AUTH_NONE verifier flavor
    push_u32(&mut out, 0); // verifier length
    push_u32(&mut out, accept_stat);
    out
}

pub(crate) fn handle_call(msg: &[u8], nfs_port: u16) -> Option<Vec<u8>> {
    let mut off = 0usize;
    let xid = take_u32(msg, &mut off)?;
    let mtype = take_u32(msg, &mut off)?;
    if mtype != 0 {
        return None; // not a CALL
    }
    let rpcvers = take_u32(msg, &mut off)?;
    if rpcvers != 2 {
        let mut out = Vec::with_capacity(24);
        push_u32(&mut out, xid);
        push_u32(&mut out, 1); // REPLY
        push_u32(&mut out, 1); // MSG_DENIED
        push_u32(&mut out, 0); // RPC_MISMATCH
        push_u32(&mut out, 2);
        push_u32(&mut out, 2);
        return Some(out);
    }
    let prog = take_u32(msg, &mut off)?;
    let vers = take_u32(msg, &mut off)?;
    let proc = take_u32(msg, &mut off)?;
    // credentials + verifier
    let _cred_flavor = take_u32(msg, &mut off)?;
    skip_opaque(msg, &mut off)?;
    let _verf_flavor = take_u32(msg, &mut off)?;
    skip_opaque(msg, &mut off)?;

    if prog != PORTMAP_PROG {
        return Some(accepted_header(xid, 1)); // PROG_UNAVAIL
    }
    if vers != VERSION {
        let mut out = accepted_header(xid, 2); // PROG_MISMATCH
        push_u32(&mut out, VERSION);
        push_u32(&mut out, VERSION);
        return Some(out);
    }
    match proc {
        0 => Some(accepted_header(xid, 0)),
        3 => {
            // GETPORT(mapping) -> port
            let prog = take_u32(msg, &mut off)?;
            let vers = take_u32(msg, &mut off)?;
            let prot = take_u32(msg, &mut off)?;
            let _port = take_u32(msg, &mut off)?;
            let port = getport(prog, vers, prot, nfs_port);
            let mut out = accepted_header(xid, 0);
            push_u32(&mut out, port);
            Some(out)
        }
        4 => {
            // DUMP() -> pmaplist
            let mut out = accepted_header(xid, 0);
            for (prog, vers) in [(NFS_PROG, 3u32), (MOUNT_PROG, 3u32)] {
                push_u32(&mut out, 1); // next != NULL
                push_u32(&mut out, prog);
                push_u32(&mut out, vers);
                push_u32(&mut out, IPPROTO_TCP);
                push_u32(&mut out, nfs_port as u32);
            }
            push_u32(&mut out, 0); // end of list
            Some(out)
        }
        _ => Some(accepted_header(xid, 3)), // PROC_UNAVAIL
    }
}

fn getport(prog: u32, vers: u32, prot: u32, nfs_port: u16) -> u32 {
    let is_tcp = prot == IPPROTO_TCP;
    if is_tcp && vers == 3 && (prog == NFS_PROG || prog == MOUNT_PROG) {
        nfs_port as u32
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(prog: u32, vers: u32, proc: u32, args: &[u32]) -> Vec<u8> {
        let mut msg = Vec::new();
        for v in [0x1234, 0, 2, prog, vers, proc, 0, 0, 0, 0] {
            push_u32(&mut msg, v);
        }
        for v in args {
            push_u32(&mut msg, *v);
        }
        msg
    }

    #[test]
    fn getport_returns_nfs_port_for_nfs_and_mount_tcp() {
        let msg = call(PORTMAP_PROG, 2, 3, &[NFS_PROG, 3, IPPROTO_TCP, 0]);
        let reply = handle_call(&msg, 2049).unwrap();
        assert_eq!(&reply[reply.len() - 4..], &2049u32.to_be_bytes());
        let msg = call(PORTMAP_PROG, 2, 3, &[MOUNT_PROG, 3, IPPROTO_TCP, 0]);
        let reply = handle_call(&msg, 2049).unwrap();
        assert_eq!(&reply[reply.len() - 4..], &2049u32.to_be_bytes());
        let msg = call(PORTMAP_PROG, 2, 3, &[NFS_PROG, 3, 17, 0]);
        let reply = handle_call(&msg, 2049).unwrap();
        assert_eq!(&reply[reply.len() - 4..], &0u32.to_be_bytes());
    }

    #[test]
    fn wrong_version_reports_prog_mismatch() {
        let msg = call(PORTMAP_PROG, 3, 0, &[]);
        let reply = handle_call(&msg, 2049).unwrap();
        assert_eq!(&reply[20..24], &2u32.to_be_bytes());
    }
}
