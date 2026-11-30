//! A hostile server that answers requests it has not read. Request ids count up from 1, so it
//! needs none of them to know what to answer.

use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::mpsc;

use super::*;

const VERSION: u8 = 2;
const STATUS: u8 = 101;
const HANDLE: u8 = 102;

fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let len = u32::try_from(body.len() + 1).unwrap();
    let mut packet = len.to_be_bytes().to_vec();
    packet.push(kind);
    packet.extend_from_slice(body);
    packet
}

fn string(into: &mut Vec<u8>, bytes: &[u8]) {
    into.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_be_bytes());
    into.extend_from_slice(bytes);
}

/// Answers the greeting and then reads nothing any more. For every id sent to it, it replies:
/// `handle` to request 1, "done" to every other one.
fn deaf_server(handle: Vec<u8>) -> (DuplexStream, mpsc::UnboundedSender<u32>) {
    let (near, mut far) = tokio::io::duplex(64 * 1024);
    let (ids, mut wanted) = mpsc::unbounded_channel::<u32>();
    tokio::spawn(async move {
        let len = far.read_u32().await.unwrap();
        let mut greeting = vec![0; len as usize];
        far.read_exact(&mut greeting).await.unwrap();
        far.write_all(&packet(VERSION, &3_u32.to_be_bytes()))
            .await
            .unwrap();
        while let Some(id) = wanted.recv().await {
            let mut body = id.to_be_bytes().to_vec();
            let reply = if id == 1 {
                string(&mut body, &handle);
                packet(HANDLE, &body)
            } else {
                body.extend_from_slice(&0_u32.to_be_bytes());
                string(&mut body, b"");
                string(&mut body, b"");
                packet(STATUS, &body)
            };
            if far.write_all(&reply).await.is_err() {
                break;
            }
        }
    });
    (near, ids)
}

/// Sends the reply for `id` until `request` has taken it: the server cannot know when the client
/// has made the request.
async fn answered<T>(
    ids: &mpsc::UnboundedSender<u32>,
    id: u32,
    request: impl Future<Output = T>,
) -> T {
    tokio::pin!(request);
    loop {
        // the server is gone once the client is
        let _ = ids.send(id);
        tokio::select! {
            result = &mut request => return result,
            () = tokio::time::sleep(Duration::from_millis(1)) => {}
        }
    }
}

async fn open_on_a_deaf_server(
    handle: Vec<u8>,
) -> (
    SftpClient,
    mpsc::UnboundedSender<u32>,
    Result<OpenHandle, SftpError>,
) {
    let (stream, ids) = deaf_server(handle);
    let client = SftpClient::start(stream, SftpOptions::default())
        .await
        .unwrap();
    let path = RemotePath::new(b"/file".to_vec()).unwrap();
    let file = answered(&ids, 1, client.create_file(&path, None)).await;
    (client, ids, file)
}

#[tokio::test]
async fn requests_the_server_never_reads_do_not_pile_up() {
    let (client, ids, file) = open_on_a_deaf_server(b"h".to_vec()).await;
    let file = file.unwrap();
    let data = vec![0_u8; 32 * 1024];
    let mut accepted = 0_u32;
    let mut end = Ok(());
    // 32 MiB in all, far above what an honest server can leave unread
    for id in 2..1026 {
        let write = client.write_at(&file, u64::from(accepted) * 32 * 1024, &data);
        end = answered(&ids, id, write).await;
        if end.is_err() {
            break;
        }
        accepted += 1;
    }
    assert_eq!(end, Err(SftpError::Lost), "{accepted} writes were taken");
    assert!(client.is_lost());
    // about 512 requests wait to be sent at most
    assert!(accepted < 600, "{accepted} writes were taken");
}

/// Answers the greeting, then takes `taken` bytes of what the client sends for every reply it
/// sends: less than a request is long, so what waits to be sent grows all the time.
fn slow_server(taken: usize) -> (DuplexStream, mpsc::UnboundedSender<u32>) {
    let (near, mut far) = tokio::io::duplex(1024);
    let (ids, mut wanted) = mpsc::unbounded_channel::<u32>();
    tokio::spawn(async move {
        let len = far.read_u32().await.unwrap();
        let mut greeting = vec![0; len as usize];
        far.read_exact(&mut greeting).await.unwrap();
        far.write_all(&packet(VERSION, &3_u32.to_be_bytes()))
            .await
            .unwrap();
        let mut bytes = vec![0; taken];
        while let Some(id) = wanted.recv().await {
            let mut body = id.to_be_bytes().to_vec();
            body.extend_from_slice(&0_u32.to_be_bytes());
            string(&mut body, b"");
            string(&mut body, b"");
            if far.read_exact(&mut bytes).await.is_err()
                || far.write_all(&packet(STATUS, &body)).await.is_err()
            {
                break;
            }
        }
    });
    (near, ids)
}

/// A removal of "/f" is 15 bytes on the wire; the server takes 10 for each that it confirms.
#[tokio::test]
async fn requests_the_server_reads_too_slowly_do_not_pile_up() {
    let (stream, ids) = slow_server(10);
    let client = SftpClient::start(stream, SftpOptions::default())
        .await
        .unwrap();
    let path = RemotePath::new(b"/f".to_vec()).unwrap();
    let mut accepted = 0_u32;
    let mut end = Ok(());
    for id in 1..5000 {
        let remove = client.remove_file(&path);
        tokio::pin!(remove);
        // the request is made by the first poll; only then the reply goes out
        end = tokio::select! {
            biased;
            end = &mut remove => end,
            () = async {
                let _ = ids.send(id);
                std::future::pending().await
            } => unreachable!(),
        };
        if end.is_err() {
            break;
        }
        accepted += 1;
    }
    assert_eq!(end, Err(SftpError::Lost), "{accepted} removals were taken");
    assert!(client.is_lost());
    // about 512 unsent requests, each taken three removals apart
    assert!(accepted < 2000, "{accepted} removals were taken");
}

/// Reads every request whole and confirms it, over a pipe that takes a few bytes at a time.
fn honest_server() -> DuplexStream {
    let (near, mut far) = tokio::io::duplex(7);
    tokio::spawn(async move {
        loop {
            let Ok(len) = far.read_u32().await else {
                break;
            };
            let mut request = vec![0; len as usize];
            if far.read_exact(&mut request).await.is_err() {
                break;
            }
            // the greeting (type 1) has a version where the others have an id
            let reply = if request[0] == 1 {
                packet(VERSION, &3_u32.to_be_bytes())
            } else {
                let mut body = request[1..5].to_vec();
                body.extend_from_slice(&0_u32.to_be_bytes());
                string(&mut body, b"");
                string(&mut body, b"");
                packet(STATUS, &body)
            };
            if far.write_all(&reply).await.is_err() {
                break;
            }
        }
    });
    near
}

/// Many requests under way at once, some of them given up, far more than 512 in all: a server
/// that reads what it is sent is never cut off.
#[tokio::test]
async fn an_honest_server_with_many_requests_under_way_stays_connected() {
    let client = SftpClient::start(honest_server(), SftpOptions::default())
        .await
        .unwrap();
    let path = RemotePath::new(b"/f".to_vec()).unwrap();
    for _ in 0..8 {
        for _ in 0..20 {
            let given_up = client.remove_file(&path);
            tokio::pin!(given_up);
            // made by the first poll, then dropped
            tokio::select! {
                biased;
                _ = &mut given_up => {}
                () = std::future::ready(()) => {}
            }
        }
        let mut under_way = tokio::task::JoinSet::new();
        for _ in 0..100 {
            let (client, path) = (client.clone(), path.clone());
            under_way.spawn(async move { client.remove_file(&path).await });
        }
        while let Some(removed) = under_way.join_next().await {
            assert_eq!(removed.unwrap(), Ok(()));
        }
    }
    assert!(!client.is_lost());
}

#[tokio::test]
async fn a_handle_longer_than_the_protocol_allows_ends_the_client() {
    let (client, _ids, file) = open_on_a_deaf_server(vec![b'h'; 257]).await;
    assert_eq!(file.map(drop), Err(SftpError::Lost));
    assert!(client.is_lost());
}

#[tokio::test]
async fn a_handle_of_256_bytes_is_taken() {
    let (client, _ids, file) = open_on_a_deaf_server(vec![b'h'; 256]).await;
    assert!(file.is_ok());
    assert!(!client.is_lost());
}
