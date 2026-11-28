use chrono::{Local, NaiveDate, NaiveDateTime, Timelike};
use image::{DynamicImage, EncodableLayout, ImageBuffer, RgbImage, Rgba};
use plotters::{
    backend::{BitMapBackend, DrawingBackend},
    chart::{ChartBuilder, LabelAreaPosition},
    coord::{Shift, combinators::BindKeyPoints},
    drawing::{DrawingArea, IntoDrawingArea},
    element::{Circle, PathElement, Rectangle},
    series::LineSeries,
    style::{
        BLACK, BLUE, Color, FontStyle, GREEN, IntoFont, IntoTextStyle, RED, RGBColor,
        register_font,
        text_anchor::{HPos, Pos, VPos},
    },
};
use resvg::usvg::Font;

use crate::{
    api,
    parsers::weather::parse_weather_data,
    render::{
        display::display_image_from_memory,
        dither::{convert_pixmap_to_epaper_pallete, floyd_steinberg},
        image_util::image_to_pixmap,
    },
    storage::save_image_to_storage,
    types::{
        Day::Today,
        ImageType::Dashboard,
        Stage::{Processed, Raw},
        TimeOfDay::Morning,
    },
};

struct Section<'a> {
    content_area: DrawingArea<BitMapBackend<'a>, Shift>,
    height: u32,
    width: u32,
}

pub struct WeatherPoint {
    pub time: NaiveDateTime,
    pub temp_c: f64,
    pub precip_mm: f64,
}

pub struct WeatherGraphConfig {
    pub min_hour: u32,
    pub max_hour: u32,
    pub min_temp: f64,
    pub max_temp: f64,
    pub min_precip: f64,
    pub max_precip: f64,
}

impl WeatherGraphConfig {
    pub fn from_data(data: &[WeatherPoint]) -> Self {
        fn min_max(values: impl Iterator<Item = f64>) -> (f64, f64) {
            let (lo, hi) = values.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
            if lo > hi {
                (0.0, 1.0)
            } else if lo == hi {
                (lo - 0.5, hi + 0.5)
            } else {
                (lo, hi)
            }
        }

        let (min_hour, max_hour) = min_max(data.iter().map(|p| p.time.hour() as f64));
        let (min_temp, max_temp) = min_max(data.iter().map(|p| p.temp_c));
        let (min_precip, max_precip) = min_max(data.iter().map(|p| p.precip_mm));

        Self {
            min_hour: min_hour.max(0.0) as u32,
            max_hour: max_hour.ceil() as u32,
            min_temp,
            max_temp,
            min_precip,
            max_precip,
        }
    }
}

fn mock_weather() -> Vec<WeatherPoint> {
    let day = NaiveDate::from_ymd_opt(2026, 11, 29).unwrap();
    let temps = [
        3.1, 2.8, 2.5, 2.9, 4.2, 5.8, 7.1, 8.3, 9.0, 9.4, 9.1, 8.2, 7.0, 6.1, 5.4, 4.9, 4.5, 4.1,
    ];
    let precip = [
        0.0, 0.0, 0.1, 0.4, 1.2, 0.8, 0.2, 0.0, 0.0, 0.0, 0.3, 1.5, 2.4, 1.1, 0.4, 0.0, 0.0, 0.0,
    ];

    (0..temps.len())
        .map(|i| WeatherPoint {
            time: day.and_hms_opt(6 + i as u32, 0, 0).unwrap(),
            temp_c: temps[i],
            precip_mm: precip[i],
        })
        .collect()
}

fn to_steps(points: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(points.len() * 2);
    for w in points.windows(2) {
        let (x0, y0) = w[0];
        let (x1, _) = w[1];
        out.push((x0, y0));
        out.push((x1, y0));
    }
    if let Some(&last) = points.last() {
        out.push(last);
    }
    out
}

impl<'a> Section<'a> {
    fn new(
        height: u32,
        padding_top: u32,
        padding_bottom: u32,
        padding_left: u32,
        padding_right: u32,
        free_space: &mut DrawingArea<BitMapBackend<'a>, Shift>,
    ) -> Section<'a> {
        let width = 480 - padding_left - padding_right;
        let (content_area, b) = free_space.split_vertically(height + padding_top + padding_bottom);
        let content_area = content_area.shrink((padding_left, padding_top), (width, height));

        let section: Section = Section {
            content_area,
            height,
            width,
        };
        *free_space = b;
        section
    }

    fn draw_line_borders(&self) {
        let style_content = GREEN.stroke_width(1);

        let line_content_top =
            PathElement::new(vec![(0, 0), (self.width as i32, 0)], style_content);
        let line_content_bottom = PathElement::new(
            vec![
                (0, self.height as i32),
                (self.width as i32, self.height as i32),
            ],
            style_content,
        );
        let line_content_left =
            PathElement::new(vec![(0, 0), (0, self.height as i32)], style_content);
        let line_content_right = PathElement::new(
            vec![
                (self.width as i32, 0),
                (self.width as i32, self.height as i32),
            ],
            style_content,
        );

        self.content_area.draw(&line_content_top).unwrap();
        self.content_area.draw(&line_content_bottom).unwrap();
        self.content_area.draw(&line_content_left).unwrap();
        self.content_area.draw(&line_content_right).unwrap();
    }

    fn add_header_text(&self) {
        let now = Local::now();
        let weekday = now.format("%A");
        let month = now.format("%B");
        let day = now.format("%d");

        let text_style = ("yanone", 40)
            .into_font()
            .style(FontStyle::Bold)
            .with_color(BLACK)
            .into_text_style(&self.content_area);
        let day = format!("{weekday}, {day} {month}");
        self.content_area
            .draw_text(&day, &text_style, (0, 20))
            .unwrap();
    }

    async fn add_weather_graph(&self) {
        let data = mock_weather();
        let cfg = WeatherGraphConfig::from_data(&data);
        self.draw_weather_graph(&data, &cfg);
    }

    fn draw_weather_graph(&self, data: &[WeatherPoint], cfg: &WeatherGraphConfig) {
        let hour_tick_step: u32 = 3; // label every N hours
        let x_range = cfg.min_hour as f64..cfg.max_hour as f64;
        let label_font = ("yanone", 15).into_font();

        // primary coord = temperature (left), secondary coord = precipitation (right)
        let mut chart = ChartBuilder::on(&self.content_area)
            .margin(5)
            .set_label_area_size(LabelAreaPosition::Left, 35)
            .set_label_area_size(LabelAreaPosition::Right, 40)
            .set_label_area_size(LabelAreaPosition::Bottom, 20)
            .build_cartesian_2d(x_range.clone(), cfg.min_temp..cfg.max_temp)
            .unwrap()
            .set_secondary_coord(x_range, cfg.min_precip..cfg.max_precip);

        let hour_count = (cfg.max_hour - cfg.min_hour + 1) as usize;

        // left axis + bottom axis (ONLY ONCE)
        chart
            .configure_mesh()
            .disable_mesh()
            .x_labels(hour_count) // forces a 1-hour step; formatter hides the ones we don't want
            .x_label_formatter(&|x| {
                let h = x.round() as u32;
                let is_whole_hour = (x - x.round()).abs() < 1e-6;
                if is_whole_hour
                    && h.saturating_sub(cfg.min_hour)
                        .is_multiple_of(hour_tick_step)
                {
                    format!("{:02}:00", h)
                } else {
                    String::new()
                }
            })
            .y_labels(7)
            .y_label_formatter(&|t| format!("{:.0}°C", t))
            .label_style(label_font.clone())
            .draw()
            .unwrap();

        // right axis
        chart
            .configure_secondary_axes()
            .y_labels(5)
            .y_label_formatter(&|p| format!("{:.1}mm", p))
            .label_style(label_font.clone())
            .draw()
            .unwrap();

        let in_range = |p: &&WeatherPoint| {
            let h = p.time.hour();
            h >= cfg.min_hour && h <= cfg.max_hour
        };

        let temps: Vec<(f64, f64)> = data
            .iter()
            .filter(in_range)
            .map(|p| (p.time.hour() as f64, p.temp_c))
            .collect();

        let precips: Vec<(f64, f64)> = data
            .iter()
            .filter(in_range)
            .map(|p| (p.time.hour() as f64, p.precip_mm))
            .collect();

        // precipitation: step line, only where it actually rains (right axis)
        chart
            .draw_secondary_series(LineSeries::new(to_steps(&precips), BLUE.stroke_width(2)))
            .unwrap();

        // temperature: step line (left axis), drawn last so it's on top
        chart
            .draw_series(LineSeries::new(to_steps(&temps), RED.stroke_width(2)))
            .unwrap();
    }
}

fn init_fonts() {
    let bold: &'static [u8] = include_bytes!("../../fonts/YanoneKaffeesatz-Bold.ttf");

    register_font("yanone", FontStyle::Bold, bold).unwrap_or_else(|_| panic!("bad font"));
    register_font("yanone", FontStyle::Normal, bold).unwrap_or_else(|_| panic!("bad font"));
    register_font("sans-serif", FontStyle::Normal, bold).unwrap_or_else(|_| panic!("bad font"));
}

pub async fn run_dashboard_task() {
    init_fonts();
    let mut buf = vec![0u8; (480 * 800 * 3) as usize];

    {
        let mut root = BitMapBackend::with_buffer(&mut buf, (480, 800)).into_drawing_area();

        root.fill(&RGBColor(251, 239, 194)).unwrap();

        let day_section = Section::new(50, 50, 15, 50, 50, &mut root);
        let weather_section = Section::new(200, 15, 15, 50, 50, &mut root);
        let tasks_section = Section::new(200, 15, 15, 50, 50, &mut root);
        let garbage_section = Section::new(160, 15, 50, 50, 50, &mut root);

        day_section.draw_line_borders();
        weather_section.draw_line_borders();
        tasks_section.draw_line_borders();
        garbage_section.draw_line_borders();

        day_section.add_header_text();
        weather_section.add_weather_graph().await;
    }

    let img = RgbImage::from_raw(480, 800, buf).expect("buffer has wrong size");
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    save_image_to_storage(
        Dashboard {
            stage: Raw,
            day: Today,
            time_of_day: Morning,
        },
        png,
    )
    .await
    .unwrap();

    let mut img = image_to_pixmap(DynamicImage::ImageRgb8(img));
    convert_pixmap_to_epaper_pallete(&mut img);
    floyd_steinberg(&mut img);

    let image_bytes = img.encode_png().unwrap();
    save_image_to_storage(
        Dashboard {
            stage: Processed,
            day: Today,
            time_of_day: Morning,
        },
        image_bytes.clone(),
    )
    .await
    .unwrap();

    display_image_from_memory(
        Dashboard {
            stage: Processed,
            day: Today,
            time_of_day: Morning,
        },
        &image_bytes,
    )
    .await;
}
