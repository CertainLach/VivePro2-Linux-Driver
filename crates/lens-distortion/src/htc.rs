use serde_json::Value;

use crate::{DistortOutput, Error, Eye, LeftRightTopBottom, LensClient};

#[derive(Debug, Clone, Copy, PartialEq)]
enum ModelKind {
	TraditionalSimple,
	TraditionalWithTangential,
	RadialTangentialPrism,
	StrengthenHighOrder,
}

impl ModelKind {
	fn from_name(name: &str) -> Result<Self, Error> {
		match name {
			"traditional_simple" => Ok(Self::TraditionalSimple),
			"traditional_with_tangential" => Ok(Self::TraditionalWithTangential),
			"radial_tangential_prism" => Ok(Self::RadialTangentialPrism),
			"strengthen_high_order" => Ok(Self::StrengthenHighOrder),
			_ => Err(Error::Fatal("unsupported htc distortion model_type")),
		}
	}
}

#[derive(Debug, Clone)]
struct ChannelCoeffs {
	k: [f64; 13],
	p: [f64; 6],
	s: [f64; 4],
}

#[derive(Debug, Clone)]
struct EyeParams {
	center_x: f64,
	center_y: f64,
	enlarge_ratio: f64,
	grow_raw: [f32; 4],
	intrinsics: [f32; 9],
	resolution: (f64, f64),
	warp_pre: [f64; 9],
	warp_post: [f64; 9],
	model: ModelKind,
	// Indexed by DLL color index: 0 = blue, 1 = green, 2 = red.
	coeffs: [ChannelCoeffs; 3],
}

pub struct HtcLens {
	eyes: [EyeParams; 2],
}

fn num(v: &Value, key: &str) -> Result<f64, Error> {
	v.get(key)
		.and_then(Value::as_f64)
		.ok_or(Error::Fatal("missing numeric lens field"))
}

fn num_either(v: &Value, key: &str, side: &str) -> Result<f64, Error> {
	match v.get(key) {
		Some(n) if n.is_number() => n.as_f64().ok_or(Error::Fatal("bad numeric lens field")),
		Some(obj) => obj
			.get(side)
			.and_then(Value::as_f64)
			.ok_or(Error::Fatal("missing per-eye numeric lens field")),
		None => Err(Error::Fatal("missing numeric lens field")),
	}
}

fn side_str(eye: Eye) -> &'static str {
	match eye {
		Eye::Left => "left",
		Eye::Right => "right",
	}
}

fn parse_eye(root: &Value, eye: Eye, global_res: (f64, f64)) -> Result<EyeParams, Error> {
	let side = side_str(eye);
	let version_s = root
		.get("version")
		.and_then(Value::as_str)
		.unwrap_or("1.10");
	let minor = version_s
		.split_once('.')
		.and_then(|(_, m)| m.parse::<u32>().ok())
		.unwrap_or(10);
	// LibLensDistortion.dll truncates scale_ratio to an integer divisor (1.07 -> 1, 2.5 -> 2).
	let scale_div = if minor >= 7 {
		root.get("scale_ratio")
			.and_then(Value::as_f64)
			.map(|s| s as u32)
			.unwrap_or(1)
			.max(1) as f64
	} else {
		1.0
	};
	let eff_w = global_res.0 / scale_div;
	let eff_h = global_res.1 / scale_div;

	let model_name = root
		.get("model_type")
		.and_then(Value::as_str)
		.ok_or(Error::Fatal("missing model_type"))?;
	let model = ModelKind::from_name(model_name)?;

	let center_x = root["center"][side]["x"]
		.as_f64()
		.ok_or(Error::Fatal("missing center.x"))?;
	let center_y = root["center"][side]["y"]
		.as_f64()
		.ok_or(Error::Fatal("missing center.y"))?;

	let scale = num_either(root, "scale", side)?;
	let enlarge_ratio = num_either(root, "enlarge_ratio", side)?;
	let normalized_radius = num(root, "normalizedRadius")?;

	let mut intr = [0.0f32; 9];
	let intr_node = &root["intrinsics"][side];
	for r in 0..3 {
		for c in 0..3 {
			let mut val = intr_node[r][c]
				.as_f64()
				.ok_or(Error::Fatal("bad intrinsics matrix"))?;
			if minor == 5 && r == c && r < 2 {
				val *= 0.5;
			}
			intr[r * 3 + c] = val as f32;
		}
	}
	if minor == 8 {
		let base = if matches!(eye, Eye::Left) {
			14882.253_f32
		} else {
			14861.041_f32
		};
		let t1 = ((base / (scale as f32)) as f64 / 1000.0) as f32;
		let new_focal = (t1 as f64 * 1000.0 / 21.14999961853027_f64 / (global_res.0 * 0.5)) as f32;
		intr[0] = new_focal;
		intr[4] = new_focal;
	}
	intr[2] = (center_x / (eff_w * 0.5)) as f32;
	intr[5] = ((-center_y) / (eff_h * 0.5)) as f32;

	let mut grow = [0.0f32; 4];
	let keys = [
		"grow_for_undistort",
		"grow_for_undistort2",
		"grow_for_undistort3",
		"grow_for_undistort4",
	];
	for i in 0..4 {
		if i > 0 && minor < 8 {
			grow[i] = 0.0;
		} else {
			grow[i] = root[&keys[i]][side]
				.as_f64()
				.ok_or(Error::Fatal("missing grow_for_undistort field"))?
				as f32;
		}
	}

	let r = normalized_radius / (scale_div * scale);
	let cx_px = eff_w / 2.0 + center_x;
	let cy_px = eff_h / 2.0 + center_y;
	let warp_post = [r, 0.0, cx_px, 0.0, r, cy_px, 0.0, 0.0, 1.0];
	let warp_pre = [
		1.0 / r,
		0.0,
		-cx_px / r,
		0.0,
		1.0 / r,
		-cy_px / r,
		0.0,
		0.0,
		1.0,
	];

	let (k_count, p_count, s_count) = match model {
		ModelKind::TraditionalSimple => (3, 0, 0),
		ModelKind::TraditionalWithTangential => (3, 2, 0),
		ModelKind::RadialTangentialPrism => (5, 2, 2),
		ModelKind::StrengthenHighOrder => (12, 6, 4),
	};
	let dc = &root["distortion_coeff"][side];
	let color_keys = ["blue", "green", "red"];
	let mut coeffs = Vec::with_capacity(3);
	for &cname in &color_keys {
		let cn = &dc[cname];
		let mut k = [0.0f64; 13];
		k[0] = 1.0;
		for i in 0..k_count {
			let key = format!("k{}", i + 1);
			k[i + 1] = cn[&key].as_f64().unwrap_or(0.0);
		}
		let mut p = [0.0f64; 6];
		for (i, slot) in p.iter_mut().enumerate().take(p_count) {
			let key = format!("p{}", i + 1);
			*slot = cn[&key].as_f64().unwrap_or(0.0);
		}
		let mut s = [0.0f64; 4];
		for (i, slot) in s.iter_mut().enumerate().take(s_count) {
			let key = format!("s{}", i + 1);
			*slot = cn[&key].as_f64().unwrap_or(0.0);
		}
		coeffs.push(ChannelCoeffs { k, p, s });
	}

	Ok(EyeParams {
		center_x,
		center_y,
		enlarge_ratio,
		grow_raw: grow,
		intrinsics: intr,
		resolution: (eff_w, eff_h),
		warp_pre,
		warp_post,
		model,
		coeffs: coeffs.try_into().map_err(|_| Error::Fatal("coeff count"))?,
	})
}

fn transform(m: &[f64; 9], x: f64, y: f64) -> (f64, f64) {
	let z = m[6] * x + m[7] * y + m[8];
	(
		(m[0] * x + m[1] * y + m[2]) / z,
		(m[3] * x + m[4] * y + m[5]) / z,
	)
}

impl EyeParams {
	fn model_pixel(&self, channel: usize, px: f64, py: f64) -> (f64, f64) {
		let (x0, y0) = transform(&self.warp_pre, px, py);
		let c = &self.coeffs[channel];
		let (ux, uy) = match self.model {
			ModelKind::TraditionalSimple
			| ModelKind::TraditionalWithTangential
			| ModelKind::RadialTangentialPrism => {
				let x = x0;
				let y = y0;
				let r2 = x * x + y * y;
				let k = &c.k;
				let radial = if self.model == ModelKind::RadialTangentialPrism {
					((((r2 * k[1] + 1.0) + r2 * r2 * k[2]) + r2 * r2 * r2 * k[3])
						+ (r2 * r2) * (r2 * r2) * k[4])
						+ (r2 * r2) * (r2 * r2) * r2 * k[5]
				} else {
					(1.0 + r2 * k[1]) + r2 * r2 * k[2] + (r2 * r2 * r2) * k[3]
				};
				let mut u = x * radial;
				let mut v = y * radial;
				if self.model != ModelKind::TraditionalSimple {
					let (p1, p2) = (c.p[0], c.p[1]);
					u += p2 * (2.0 * x * x + r2) + 2.0 * p1 * x * y;
					v += p1 * (2.0 * y * y + r2) + 2.0 * p2 * x * y;
					if self.model == ModelKind::RadialTangentialPrism {
						u += r2 * c.s[0];
						v += r2 * c.s[1];
					}
				}
				(u, v)
			}
			ModelKind::StrengthenHighOrder => {
				let x = x0;
				let y = y0;
				let x2 = x * x;
				let y2 = y * y;
				let r2 = x2 + y2;
				let r = r2.sqrt();
				let r4 = r2 * r2;
				let r6 = r4 * r2;
				let mut radial_series = 0.0;
				let mut rp = 1.0;
				for &kj in &c.k {
					radial_series += rp * kj;
					rp *= r;
				}
				let p = &c.p;
				let s = &c.s;
				let xsq3 = (x * 3.0) * x;
				let xsq4_ysq = (((x * 4.0) * x) * y) * y;
				let xsq2 = (x + x) * x;
				let y_2x = y * (x + x);
				let poly_xy = xsq2 * x * y + y * y_2x * y;
				let y_2x_r4 = y_2x * r4;
				let xt1 = (xsq3 * x2 + xsq4_ysq + y2 * y2) * p[1];
				let xt2 = (xsq3 + y2) * p[0];
				let xt3 = (xsq2 * r4 + r6) * p[2];
				let xt4 = y_2x * p[3];
				let xt5 = p[4] * poly_xy;
				let xt6 = p[5] * y_2x_r4;
				let yt1 = 2.0 * p[0] * x * y;
				let yt2 = p[1] * poly_xy;
				let yt3 = p[2] * y_2x_r4;
				let yt4 = (y * 3.0 * y + x2) * p[3];
				let yt5 = (x2 * x2 + xsq4_ysq + y2 * (y2 * 3.0)) * p[4];
				let yt6 = (((y + y) * y) * r4 + r6) * p[5];
				let x_tangential = xt1 + xt2 + xt3 + xt4 + xt5 + xt6;
				let y_tangential = yt1 + yt2 + yt3 + yt4 + yt5 + yt6;
				(
					radial_series * x + x_tangential + r2 * s[0] + r4 * s[1],
					radial_series * y + y_tangential + r2 * s[2] + r4 * s[3],
				)
			}
		};
		transform(&self.warp_post, ux, uy)
	}

	fn grow_for_undistort(&self, eye_idx: usize) -> [f32; 4] {
		let g = self.grow_raw;
		if g[2] == 0.0 {
			[g[0]; 4]
		} else if eye_idx == 1 {
			[g[1], g[0], g[2], g[3]]
		} else {
			g
		}
	}

	fn grow_remap(&self, eye_idx: usize, u_in: f32, v_in: f32) -> [f32; 2] {
		let fx = self.intrinsics[0];
		let fy = self.intrinsics[4];
		let cx = self.intrinsics[2];
		let cy = self.intrinsics[5];
		let g1_raw = self.grow_raw[0];
		let (g_b, g_c) = if eye_idx == 0 {
			(self.grow_raw[1], self.grow_raw[0])
		} else {
			(self.grow_raw[0], self.grow_raw[1])
		};
		let g3 = self.grow_raw[2];
		let g4 = self.grow_raw[3];

		let a = g1_raw + 1.0;
		let p_cx = a * (1.0 - cx) / fx;
		let v18 = a * (-1.0 - cx) / fx;
		let p_cy = a * (1.0 - cy) / fy;
		let v17 = a * (-1.0 - cy) / fy;
		let b_plus = (g_b + 1.0) * (1.0 - cx) / fx;
		let c_minus = (g_c + 1.0) * (-1.0 - cx) / fx;
		let g3_plus = (g3 + 1.0) * (1.0 - cy) / fy;
		let f16 = (g4 + 1.0) * (-1.0 - cy) / fy;

		let xn = ((u_in as f64 - 0.5) * 2.0) as f32;
		let yn = ((v_in as f64 - 0.5) * 2.0) as f32;

		let scale_x = (p_cx - v18) / (b_plus - c_minus);
		let off_x = (c_minus + b_plus) / (b_plus - c_minus);
		let t_x = ((v18 + p_cx) / (p_cx - v18) + xn) * scale_x - off_x;
		let out_u = ((t_x * 0.5_f32) as f64 + 0.5) as f32;

		let scale_y = (p_cy - v17) / (g3_plus - f16);
		let off_y = (f16 + g3_plus) / (g3_plus - f16);
		let t_y = ((v17 + p_cy) / (p_cy - v17) + yn) * scale_y - off_y;
		let out_v = ((t_y * 0.5_f32) as f64 + 0.5) as f32;
		[out_u, out_v]
	}

	fn distort_uv(&self, eye_idx: usize, uv: [f32; 2], channel: usize) -> [f32; 2] {
		let (w, h) = self.resolution;
		let u = uv[0] as f64;
		let v = uv[1] as f64;
		let px_in = u * (w - 1.0);
		let py_in = (1.0 - v) * (h - 1.0);
		let (dx, dy) = self.model_pixel(channel, px_in, py_in);
		let norm_cx = self.center_x / w + 0.5;
		let norm_cy = self.center_y / h + 0.5;
		let out_x = (norm_cx * (self.enlarge_ratio - 1.0) + dx / (w - 1.0)) / self.enlarge_ratio;
		let tmp_y = (norm_cy * (self.enlarge_ratio - 1.0) + dy / (h - 1.0)) / self.enlarge_ratio;
		let out_y = 1.0 - tmp_y;
		if self.grow_raw[2] != 0.0 {
			self.grow_remap(eye_idx, out_x as f32, out_y as f32)
		} else {
			[out_x as f32, out_y as f32]
		}
	}
}

impl HtcLens {
	pub fn from_inhouse_json(config: Value) -> Result<Self, Error> {
		let root = config
			.get("inhouse_lens_correction")
			.cloned()
			.unwrap_or(config);
		if root.get("resolution").is_some() {
			let w = root["resolution"]["width"]
				.as_f64()
				.ok_or(Error::Fatal("missing resolution.width"))?;
			let h = root["resolution"]["height"]
				.as_f64()
				.ok_or(Error::Fatal("missing resolution.height"))?;
			let left = parse_eye(&root, Eye::Left, (w, h))?;
			let right = parse_eye(&root, Eye::Right, (w, h))?;
			return Ok(Self {
				eyes: [left, right],
			});
		}
		let mut eyes = Vec::with_capacity(2);
		for eye in [Eye::Left, Eye::Right] {
			let side = side_str(eye);
			let rec = root.get(side).ok_or(Error::Fatal("missing eye record"))?;
			let w = rec["resolution"]["width"]
				.as_f64()
				.ok_or(Error::Fatal("missing resolution.width"))?;
			let h = rec["resolution"]["height"]
				.as_f64()
				.ok_or(Error::Fatal("missing resolution.height"))?;
			eyes.push(parse_eye(rec, eye, (w, h))?);
		}
		Ok(Self {
			eyes: eyes.try_into().map_err(|_| Error::Fatal("eye count"))?,
		})
	}
}

impl LensClient for HtcLens {
	fn project(&self, eye: Eye) -> Result<LeftRightTopBottom, Error> {
		let e = &self.eyes[eye as usize];
		let mut g = e.grow_for_undistort(eye as usize);
		for v in g.iter_mut() {
			*v += 1.0;
		}
		let i = e.intrinsics;
		Ok(LeftRightTopBottom {
			left: (-1.0 - i[2]) * g[0] / i[0],
			right: (1.0 - i[2]) * g[1] / i[0],
			top: (1.0 - i[5]) * g[2] / i[4],
			bottom: (-1.0 - i[5]) * g[3] / i[4],
		})
	}

	fn matrix_needs_inversion(&self) -> Result<bool, Error> {
		let v = self.project(Eye::Left)?;
		Ok(v.top > v.bottom)
	}

	fn distort(&self, eye: Eye, uv: [f32; 2]) -> Result<DistortOutput, Error> {
		let e = &self.eyes[eye as usize];
		Ok(DistortOutput {
			red: e.distort_uv(eye as usize, uv, 2),
			green: e.distort_uv(eye as usize, uv, 1),
			blue: e.distort_uv(eye as usize, uv, 0),
		})
	}

	fn set_config(&self, _config: Value) -> Result<(), Error> {
		Err(Error::Fatal("HtcLens config is immutable"))
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;

	fn sample_config(model: &str, g3: f64, scale_ratio: f64) -> Value {
		let channel = |a: f64| {
			json!({
				"k1": 0.05 + a, "k2": 0.01 - a, "k3": -0.002 + a * 0.5,
				"k4": 0.0005 + a * 0.2, "k5": -0.0001 - a * 0.1,
				"k6": 0.00002 + a * 0.01, "k7": -0.000003, "k8": 0.0000004,
				"k9": -0.00000005, "k10": 1e-8, "k11": -1e-9, "k12": 1e-10,
				"p1": 0.001 + a * 0.01, "p2": -0.001 - a * 0.01,
				"p3": 0.00001 + a * 0.001, "p4": -0.00002, "p5": 0.00003, "p6": -0.00004,
				"s1": 0.0005 + a * 0.01, "s2": -0.0003 - a * 0.01,
				"s3": -0.0002 - a * 0.01, "s4": 0.0004 + a * 0.01
			})
		};
		let dc = json!({
			"left": {"red": channel(0.0), "green": channel(0.002), "blue": channel(0.004)},
			"right": {"red": channel(0.01), "green": channel(0.012), "blue": channel(0.014)}
		});
		json!({
			"version": "1.10",
			"model_type": model,
			"hmd_model_name": "VIVE_Pro_2",
			"resolution": {"width": 2448, "height": 2448},
			"scale": {"left": 1.0, "right": 1.05},
			"scale_ratio": scale_ratio,
			"center": {"left": {"x": 30, "y": -10}, "right": {"x": -35, "y": 12}},
			"enlarge_ratio": {"left": 1.1, "right": 1.12},
			"normalizedRadius": 1860.0,
			"grow_for_undistort": {"left": 0.3, "right": 0.35},
			"grow_for_undistort2": {"left": 0.02, "right": 0.03},
			"grow_for_undistort3": {"left": g3, "right": g3 + if g3 != 0.0 { 0.002 } else { 0.0 }},
			"grow_for_undistort4": {"left": 0.015, "right": 0.01},
			"intrinsics": {
				"left": [[2400.0, 0.0, 1230.0], [0.0, 2410.0, 1220.0], [0.0, 0.0, 1.0]],
				"right": [[2405.0, 0.0, 1215.0], [0.0, 2415.0, 1235.0], [0.0, 0.0, 1.0]]
			},
			"intrinsics2": {
				"left": [[2400.0, 0.0, 1230.0], [0.0, 2410.0, 1220.0], [0.0, 0.0, 1.0]],
				"right": [[2405.0, 0.0, 1215.0], [0.0, 2415.0, 1235.0], [0.0, 0.0, 1.0]]
			},
			"distortion_coeff": dc,
			"distortion_coeff_WVR": dc,
			"distortion_coeff_modify": {"blue": {
				"k0": 0.01, "k1": 0.001, "k2": 0.0, "k3": 0.0, "k4": 0.0, "k5": 0.0,
				"k6": 0.0, "k7": 0.0, "k8": 0.0, "k9": 0.0, "k10": 0.0, "theta": 0.01
			}}
		})
	}

	#[test]
	fn per_side_factory_records_parse_inactive_fields_zeroed() {
		let mut left_rec = sample_config("strengthen_high_order", 0.39, 2.0);
		let mut right_rec = sample_config("strengthen_high_order", 0.41, 2.0);
		for field in [
			"scale",
			"enlarge_ratio",
			"grow_for_undistort",
			"grow_for_undistort2",
			"grow_for_undistort3",
			"grow_for_undistort4",
		] {
			left_rec[field]["right"] = serde_json::json!(0.0);
			right_rec[field]["left"] = serde_json::json!(0.0);
		}
		left_rec["intrinsics"]["right"] = Value::Null;
		right_rec["intrinsics"]["left"] = Value::Null;
		left_rec["center"]["right"] = json!({"x": 0, "y": 0});
		right_rec["center"]["left"] = json!({"x": 0, "y": 0});
		left_rec["distortion_coeff"]["right"] = Value::Null;
		right_rec["distortion_coeff"]["left"] = Value::Null;
		let per_side = HtcLens::from_inhouse_json(json!({
			"inhouse_lens_correction": {"left": left_rec, "right": right_rec}
		}))
		.expect("per-side config accepted");
		let l_flat =
			HtcLens::from_inhouse_json(sample_config("strengthen_high_order", 0.39, 2.0)).unwrap();
		for uv in [[0.1, 0.2], [0.5, 0.5], [0.8, 0.7]] {
			let a = per_side.distort(Eye::Left, uv).unwrap();
			let b = l_flat.distort(Eye::Left, uv).unwrap();
			assert_eq!(a.red, b.red);
		}
	}

	#[test]
	fn pure_model_is_finite_and_continuous_without_dll() {
		for model in [
			"traditional_simple",
			"traditional_with_tangential",
			"radial_tangential_prism",
			"strengthen_high_order",
		] {
			for g3 in [0.0, 0.01] {
				let cfg = sample_config(model, g3, 1.07);
				let lens = HtcLens::from_inhouse_json(json!({
					"inhouse_lens_correction": cfg.clone()
				}))
				.expect("wrapped config accepted");
				let direct = HtcLens::from_inhouse_json(cfg).unwrap();
				for eye in [Eye::Left, Eye::Right] {
					assert_eq!(
						lens.project(eye).unwrap().left,
						direct.project(eye).unwrap().left
					);
					assert!(lens.matrix_needs_inversion().unwrap());
					for i in 0..=50 {
						for j in 0..=50 {
							let uv = [i as f32 / 50.0, j as f32 / 50.0];
							let d = lens.distort(eye, uv).unwrap();
							for v in [
								d.red[0], d.red[1], d.green[0], d.green[1], d.blue[0], d.blue[1],
							] {
								assert!(
									v.is_finite() && v > -0.5 && v < 1.5,
									"{model} out of range: {v}"
								);
							}
						}
					}
				}
			}
		}
	}

	#[test]
	#[ignore = "requires LibLensDistortion.dll via LENS_DISTORT_LIBS; offline oracle check"]
	fn matches_lib_lens_distortion_dll() {
		use crate::LensLibrary;
		let dll = LensLibrary::new().expect("load LibLensDistortion.dll");
		for ver in ["1.8", "1.10"] {
			for scale_ratio in [1.0, 1.07, 2.0, 2.5] {
				for model in [
					"traditional_simple",
					"traditional_with_tangential",
					"radial_tangential_prism",
					"strengthen_high_order",
				] {
					for g3 in [0.0, 0.01] {
						let mut cfg = sample_config(model, g3, scale_ratio);
						cfg["version"] = json!(ver);
						dll.set_config(cfg.clone()).unwrap();
						let rust = HtcLens::from_inhouse_json(cfg).unwrap();
						for eye in [Eye::Left, Eye::Right] {
							let pd = dll.project(eye).unwrap();
							let pr = rust.project(eye).unwrap();
							let proj_diff = (pd.left - pr.left)
								.abs()
								.max((pd.right - pr.right).abs())
								.max((pd.top - pr.top).abs())
								.max((pd.bottom - pr.bottom).abs());
							assert!(
								proj_diff < 1e-4,
								"{ver} {model} sr={scale_ratio} proj diff {proj_diff}"
							);

							let mut max_diff = 0.0f32;
							let mut sentinel_count = 0u32;
							for i in 0..=20 {
								for j in 0..=20 {
									let uv = [i as f32 / 20.0, j as f32 / 20.0];
									let d = dll.distort(eye, uv).unwrap();
									let r = rust.distort(eye, uv).unwrap();
									if d.red[0].abs() > 3.0
										|| d.red[1].abs() > 3.0
										|| d.green[0].abs() > 3.0
										|| d.green[1].abs() > 3.0
									{
										sentinel_count += 1;
										continue;
									}
									for (a, b) in [
										(d.red[0], r.red[0]),
										(d.red[1], r.red[1]),
										(d.green[0], r.green[0]),
										(d.green[1], r.green[1]),
										(d.blue[0], r.blue[0]),
										(d.blue[1], r.blue[1]),
									] {
										max_diff = max_diff.max((a - b).abs());
									}
								}
							}
							assert!(
								max_diff < 2e-5 && sentinel_count <= 8,
								"{ver} {model} sr={scale_ratio} g3={g3} eye={} max_diff={max_diff} sentinel_count={sentinel_count}",
								eye as u32
							);
						}
					}
				}
			}
		}
	}
}
