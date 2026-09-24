"""Shared certificate profile for installation devices."""

from __future__ import annotations

import ipaddress
from datetime import datetime, timedelta
from typing import Literal, TypeAlias

from cryptography import x509
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric import ec
from cryptography.x509.oid import ExtendedKeyUsageOID, NameOID

from e87ctl.recovery import RecoveryPackage

CertificateRole: TypeAlias = Literal["coordinator", "console", "button-pad"]
CERTIFICATE_ROLES = {
    "coordinator": ExtendedKeyUsageOID.SERVER_AUTH,
    "console": ExtendedKeyUsageOID.CLIENT_AUTH,
    "button-pad": ExtendedKeyUsageOID.CLIENT_AUTH,
}


def issue_device_certificate(
    recovery: RecoveryPackage,
    *,
    role: CertificateRole,
    device_id: str,
    common_name: str,
    created_at: datetime,
) -> tuple[ec.EllipticCurvePrivateKey, x509.Certificate]:
    authority = recovery.authority
    private_key = ec.generate_private_key(ec.SECP256R1())
    expires_at = _add_years(created_at, 10)
    ca_expires = authority.certificate.not_valid_after_utc
    identity = (
        f"urn:e87canbus:device:v1:{recovery.installation_id}:"
        f"{role}:{device_id}"
    )
    alternative_names: list[x509.GeneralName] = [x509.UniformResourceIdentifier(identity)]
    eku = CERTIFICATE_ROLES[role]
    if role == "coordinator":
        alternative_names.extend(
            [
                x509.IPAddress(ipaddress.ip_address("10.42.0.1")),
                x509.DNSName(common_name),
                x509.DNSName("e87.local"),
            ]
        )
    subject_key_identifier = x509.SubjectKeyIdentifier.from_public_key(private_key.public_key())
    certificate = (
        x509.CertificateBuilder()
        .subject_name(x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, common_name)]))
        .issuer_name(authority.certificate.subject)
        .public_key(private_key.public_key())
        .serial_number(x509.random_serial_number())
        .not_valid_before(created_at - timedelta(hours=24))
        .not_valid_after(min(expires_at, ca_expires))
        .add_extension(x509.BasicConstraints(ca=False, path_length=None), critical=True)
        .add_extension(
            x509.KeyUsage(
                digital_signature=True,
                content_commitment=False,
                key_encipherment=False,
                data_encipherment=False,
                key_agreement=False,
                key_cert_sign=False,
                crl_sign=False,
                encipher_only=False,
                decipher_only=False,
            ),
            critical=True,
        )
        .add_extension(x509.SubjectAlternativeName(alternative_names), critical=False)
        .add_extension(x509.ExtendedKeyUsage([eku]), critical=False)
        .add_extension(subject_key_identifier, critical=False)
        .add_extension(
            x509.AuthorityKeyIdentifier.from_issuer_public_key(authority.private_key.public_key()),
            critical=False,
        )
        .sign(authority.private_key, hashes.SHA256())
    )
    validate_device_certificate(
        certificate, private_key, authority.certificate,
        installation_id=recovery.installation_id, role=role, device_id=device_id,
        common_name=common_name, created_at=created_at,
    )
    return private_key, certificate


def validate_device_certificate(
    certificate: x509.Certificate,
    private_key: ec.EllipticCurvePrivateKey,
    ca: x509.Certificate,
    *,
    installation_id: str,
    role: CertificateRole,
    device_id: str,
    common_name: str,
    created_at: datetime,
) -> None:
    certificate_key = certificate.public_key()
    if not isinstance(certificate_key, ec.EllipticCurvePublicKey) or not isinstance(
        certificate_key.curve, ec.SECP256R1
    ):
        raise ValueError("device certificate key is invalid")
    if private_key.public_key().public_numbers() != certificate_key.public_numbers():
        raise ValueError("device certificate key pair does not match")
    ca_key = ca.public_key()
    if not isinstance(ca_key, ec.EllipticCurvePublicKey):
        raise ValueError("installation CA key is invalid")
    ca_key.verify(
        certificate.signature,
        certificate.tbs_certificate_bytes,
        ec.ECDSA(hashes.SHA256()),
    )
    if certificate.issuer != ca.subject:
        raise ValueError("device certificate issuer is invalid")
    if certificate.subject != x509.Name([x509.NameAttribute(NameOID.COMMON_NAME, common_name)]):
        raise ValueError("device certificate subject is invalid")
    if not isinstance(certificate.signature_hash_algorithm, hashes.SHA256):
        raise ValueError("device certificate signature is invalid")
    if certificate.not_valid_before_utc != created_at - timedelta(hours=24) or (
        certificate.not_valid_after_utc != min(_add_years(created_at, 10), ca.not_valid_after_utc)
    ):
        raise ValueError("device certificate validity is invalid")
    identity = (
        f"urn:e87canbus:device:v1:{installation_id}:"
        f"{role}:{device_id}"
    )
    san = certificate.extensions.get_extension_for_class(x509.SubjectAlternativeName).value
    if san.get_values_for_type(x509.UniformResourceIdentifier) != [identity]:
        raise ValueError("device identity SAN is invalid")
    expected_eku = CERTIFICATE_ROLES[role]
    extended_usage = certificate.extensions.get_extension_for_class(x509.ExtendedKeyUsage).value
    if extended_usage != x509.ExtendedKeyUsage([expected_eku]):
        raise ValueError("device certificate role is invalid")
    constraints = certificate.extensions.get_extension_for_class(x509.BasicConstraints)
    usage = certificate.extensions.get_extension_for_class(x509.KeyUsage)
    subject_key_identifier = certificate.extensions.get_extension_for_class(
        x509.SubjectKeyIdentifier
    )
    authority_key_identifier = certificate.extensions.get_extension_for_class(
        x509.AuthorityKeyIdentifier
    )
    if (
        not constraints.critical
        or constraints.value.ca
        or not usage.critical
        or not usage.value.digital_signature
        or usage.value.content_commitment
        or usage.value.key_encipherment
        or usage.value.data_encipherment
        or usage.value.key_agreement
        or usage.value.key_cert_sign
        or usage.value.crl_sign
        or subject_key_identifier.critical
        or subject_key_identifier.value
        != x509.SubjectKeyIdentifier.from_public_key(certificate_key)
        or authority_key_identifier.critical
        or authority_key_identifier.value
        != x509.AuthorityKeyIdentifier.from_issuer_public_key(ca_key)
    ):
        raise ValueError("device certificate key usage is invalid")
    if len(certificate.extensions) != 6:
        raise ValueError("device certificate has unexpected extensions")
    if role == "coordinator":
        if san.get_values_for_type(x509.IPAddress) != [ipaddress.ip_address("10.42.0.1")]:
            raise ValueError("coordinator IP SAN is invalid")
        if san.get_values_for_type(x509.DNSName) != [common_name, "e87.local"]:
            raise ValueError("coordinator hostname SAN is invalid")


def _add_years(value: datetime, years: int) -> datetime:
    try:
        return value.replace(year=value.year + years)
    except ValueError:
        return value.replace(year=value.year + years, month=2, day=28)
