use std::{
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(3);
const MAX_PACKET_BYTES: usize = 64 * 1024;
const PROTOCOL_VERSION: i32 = 777;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerStatus {
    pub online: i32,
    pub max: i32,
    pub latency_ms: u32,
}

#[derive(Deserialize)]
struct StatusPayload {
    players: Option<PlayersPayload>,
}

#[derive(Deserialize)]
struct PlayersPayload {
    online: i32,
    max: i32,
}

pub fn ping(address: &str) -> Result<ServerStatus> {
    let (host, port) = parse_host_port(address)?;
    let socket_addr = (host.as_str(), port)
        .to_socket_addrs()?
        .next()
        .context("No se pudo resolver la dirección del servidor")?;
    let started = Instant::now();
    let mut stream = TcpStream::connect_timeout(&socket_addr, TIMEOUT)?;
    let latency_ms = started.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;

    let mut handshake = Vec::new();
    put_varint(&mut handshake, 0x00);
    put_varint(&mut handshake, PROTOCOL_VERSION);
    put_string(&mut handshake, &host)?;
    handshake.extend_from_slice(&port.to_be_bytes());
    put_varint(&mut handshake, 1); // Status intent
    write_packet(&mut stream, &handshake)?;

    write_packet(&mut stream, &[0x00])?;

    let frame = read_packet(&mut stream)?;
    let (packet_id, rest) = take_varint(&frame)?;
    ensure!(packet_id == 0x00, "Respuesta de estado inesperada");
    let (json_len, json_bytes) = take_varint(rest)?;
    ensure!(
        json_len >= 0 && (json_len as usize) <= json_bytes.len(),
        "JSON de estado truncado"
    );
    let payload: StatusPayload = serde_json::from_slice(&json_bytes[..json_len as usize])?;
    let players = payload.players.unwrap_or(PlayersPayload { online: 0, max: 0 });
    Ok(ServerStatus {
        online: players.online.max(0),
        max: players.max.max(0),
        latency_ms,
    })
}

pub fn parse_host_port(raw: &str) -> Result<(String, u16)> {
    let trimmed = raw.trim();
    ensure!(!trimmed.is_empty(), "Dirección de servidor vacía");
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (host, after) = rest.split_once(']').context("Dirección IPv6 inválida")?;
        let port = match after {
            "" => 25565,
            p => p
                .strip_prefix(':')
                .context("Puerto IPv6 inválido")?
                .parse::<u16>()?,
        };
        return Ok((host.to_owned(), port));
    }
    match trimmed.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => {
            ensure!(!host.is_empty(), "Host vacío");
            Ok((host.to_owned(), port.parse::<u16>()?))
        }
        _ => Ok((trimmed.to_owned(), 25565)),
    }
}

fn write_packet(stream: &mut impl Write, payload: &[u8]) -> Result<()> {
    let mut header = Vec::with_capacity(5);
    put_varint(&mut header, i32::try_from(payload.len())?);
    stream.write_all(&header)?;
    stream.write_all(payload)?;
    stream.flush()?;
    Ok(())
}

fn read_packet(stream: &mut impl Read) -> Result<Vec<u8>> {
    let len = read_varint(stream)?;
    ensure!(
        len > 0 && (len as usize) <= MAX_PACKET_BYTES,
        "Tamaño de paquete de estado inválido"
    );
    let mut buf = vec![0u8; len as usize];
    stream.read_exact(&mut buf)?;
    Ok(buf)
}

fn put_varint(out: &mut Vec<u8>, value: i32) {
    let mut v = value as u32;
    loop {
        if (v & !0x7f) == 0 {
            out.push(v as u8);
            return;
        }
        out.push(((v & 0x7f) | 0x80) as u8);
        v >>= 7;
    }
}

fn put_string(out: &mut Vec<u8>, value: &str) -> Result<()> {
    put_varint(out, i32::try_from(value.len())?);
    out.extend_from_slice(value.as_bytes());
    Ok(())
}

fn read_varint(reader: &mut impl Read) -> Result<i32> {
    let mut num = 0u32;
    let mut shift = 0u32;
    let mut byte = [0u8; 1];
    for _ in 0..5 {
        reader.read_exact(&mut byte)?;
        num |= u32::from(byte[0] & 0x7f) << shift;
        if (byte[0] & 0x80) == 0 {
            return Ok(num as i32);
        }
        shift += 7;
    }
    bail!("VarInt demasiado largo")
}

fn take_varint(mut bytes: &[u8]) -> Result<(i32, &[u8])> {
    let mut num = 0u32;
    let mut shift = 0u32;
    for _ in 0..5 {
        let (&first, rest) = bytes.split_first().context("VarInt truncado")?;
        bytes = rest;
        num |= u32::from(first & 0x7f) << shift;
        if (first & 0x80) == 0 {
            return Ok((num as i32, bytes));
        }
        shift += 7;
    }
    bail!("VarInt demasiado largo")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_host_and_port_variants() -> Result<()> {
        assert_eq!(parse_host_port("play.dreamsborne.net")?, ("play.dreamsborne.net".into(), 25565));
        assert_eq!(parse_host_port("127.0.0.1:25810")?, ("127.0.0.1".into(), 25810));
        assert_eq!(parse_host_port("[::1]:25570")?, ("::1".into(), 25570));
        assert!(parse_host_port("").is_err());
        Ok(())
    }

    #[test]
    fn varint_roundtrip() -> Result<()> {
        for value in [0, 1, 127, 128, 777, 65535] {
            let mut buf = Vec::new();
            put_varint(&mut buf, value);
            let (decoded, rest) = take_varint(&buf)?;
            assert_eq!(decoded, value);
            assert!(rest.is_empty());
        }
        Ok(())
    }
}
